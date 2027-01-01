//! A virtio console device (VIRTIO 1.3, section 5.3) on the virtio MMIO
//! transport (`virtio_mmio.rs`), at the physical address that a
//! `[[virtio_console]]` entry of the KMiri config gives.
//!
//! What the device does with the buffers of the receive and transmit queues
//! is rust-vmm's `virtio-console` (`Console`). The rest is QEMU's
//! `virtio-serial` with one console port (`hw/char/virtio-serial-bus.c`,
//! QEMU 10.1), as its drivers see it:
//!
//! - Features: `VIRTIO_CONSOLE_F_MULTIPORT` and `VIRTIO_CONSOLE_F_EMERG_WRITE`
//!   (QEMU's defaults `max_ports=31`, `emergency-write=on`), with the ring
//!   features of the other devices. Multiple ports are not modelled: a driver
//!   that accepts them is reported (`VirtioDevice::modelled_features`).
//! - Queues: 64, as with 31 ports: receive and transmit of port 0 (128
//!   entries each), the two control queues (32), then those of the other
//!   ports (128). Only the first two are used without multiple ports.
//! - Configuration: `cols` and `rows` are 0 (no `VIRTIO_CONSOLE_F_SIZE`),
//!   `max_nr_ports` is 31. A non-zero write to `emerg_wr` sends its low byte
//!   to the output and reads back as 0.
//! - The output is standard output.
//! - The input is that of the config entry (`[[virtio_console.input]]`), each
//!   piece of which arrives at its time (`console_output.rs`, `InputQueue`).
//!   When a piece has arrived, the device fills the receive buffers the driver
//!   has made available, then and whenever the driver notifies it of more; what
//!   does not fit yet stays in the device. A reset neither drops nor repeats
//!   input. (QEMU gets its input from a character backend, which keeps what the
//!   device has no buffer for.)

use std::io::{self, Write, stdout};

use serde::Deserialize;
use virtio_console::console::{Console, MAX_CAPACITY};
use virtio_queue::QueueT;
use vm_memory::bitmap::BitmapSlice;
use vm_memory::{VolatileMemoryError, VolatileSlice, WriteVolatile};

use super::console_output::{InputQueue, console_shows};
use super::virtio::{
    F_EVENT_IDX, F_INDIRECT_DESC, F_RING_RESET, F_VERSION_1, NOT_ACCEPTED_INDIRECT, Queue,
    VirtioDevice, uses_indirect,
};
use crate::*;

const DEVICE_ID_CONSOLE: u32 = 3;
const F_MULTIPORT: u64 = 1 << 1;
const F_EMERG_WRITE: u64 = 1 << 2;
/// QEMU's default `max_ports`.
const MAX_PORTS: u32 = 31;
const RECEIVEQ: usize = 0;
const TRANSMITQ: usize = 1;
/// The offset of `emerg_wr` in `struct virtio_console_config`.
const EMERG_WR: u64 = 8;

/// The queues of a device with 31 ports, in QEMU's order.
const QUEUE_SIZES: [u32; 64] = {
    let mut sizes = [128; 64];
    sizes[2] = 32;
    sizes[3] = 32;
    sizes
};

/// The most input a console may have in the config: what `Console` buffers.
pub const VIRTIO_CONSOLE_MAX_INPUT: usize = MAX_CAPACITY;

/// `[[virtio_console]]` in the KMiri config.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VirtioConsoleConfigToml {
    /// The physical address of the register window, outside RAM.
    pub base_addr: u64,
    /// The number of its interrupt line (`irq.rs`).
    pub irq: u32,
    /// The nanoseconds from a notification until the device acts on it, as
    /// for `[[virtio_blk]]`.
    #[serde(default = "super::virtio::default_delay")]
    pub delay: u64,
    /// What the console receives.
    #[serde(default)]
    pub input: Vec<VirtioConsoleInputToml>,
}

/// `[[virtio_console.input]]` in the KMiri config: `bytes` arrive `delay`
/// nanoseconds after a console has shown `after` (`InputQueue`).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VirtioConsoleInputToml {
    #[serde(default)]
    pub after: String,
    #[serde(default)]
    pub delay: u64,
    pub bytes: String,
}

/// Standard output, as the console that the kernel prints on.
struct Out;

impl Write for Out {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let _ignore = stdout().write_all(buf);
        console_shows(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        stdout().flush()
    }
}

impl WriteVolatile for Out {
    fn write_volatile<B: BitmapSlice>(
        &mut self,
        buf: &VolatileSlice<'_, B>,
    ) -> Result<usize, VolatileMemoryError> {
        let mut bytes = vec![0u8; buf.len()];
        let copied = buf.copy_to(&mut bytes[..]);
        self.write(&bytes[..copied]).map_err(VolatileMemoryError::IOError)
    }
}

pub struct VirtioConsole {
    console: Console<Out>,
    /// The input of the config entry that has not arrived.
    input: InputQueue<Vec<u8>>,
}

impl VirtioConsole {
    /// A console that receives `input`, at most `VIRTIO_CONSOLE_MAX_INPUT`
    /// bytes.
    pub fn new(input: &[VirtioConsoleInputToml]) -> Self {
        let console =
            Console::new_with_capacity(MAX_CAPACITY, Out).expect("the capacity is the maximum one");
        let input = InputQueue::new(input.iter().map(|entry| {
            (entry.after.as_bytes().to_vec(), entry.delay, entry.bytes.as_bytes().to_vec())
        }));
        VirtioConsole { console, input }
    }
}

impl VirtioDevice for VirtioConsole {
    fn device_id(&self) -> u32 {
        DEVICE_ID_CONSOLE
    }

    fn features(&self) -> u64 {
        F_VERSION_1 | F_INDIRECT_DESC | F_EVENT_IDX | F_RING_RESET | F_MULTIPORT | F_EMERG_WRITE
    }

    /// Accepting indirect descriptors or queue reset only allows the driver
    /// to use them; using one is reported (`Queue::pop`, the transport). The
    /// event index is the core's (`VirtioCore::act`).
    fn modelled_features(&self) -> u64 {
        F_VERSION_1 | F_INDIRECT_DESC | F_EVENT_IDX | F_RING_RESET | F_EMERG_WRITE
    }

    fn queue_sizes(&self) -> &'static [u32] {
        &QUEUE_SIZES
    }

    /// `struct virtio_console_config`: `le16 cols`, `le16 rows`,
    /// `le32 max_nr_ports`, `le32 emerg_wr`.
    fn read_config(&self, offset: u64, size: u64) -> u64 {
        let mut config = [0u8; 12];
        config[4..8].copy_from_slice(&MAX_PORTS.to_le_bytes());
        let mut value = 0u64;
        for i in (0..size as usize).rev() {
            value = value << 8 | u64::from(config.get(offset as usize + i).copied().unwrap_or(0));
        }
        value
    }

    /// A non-zero write to `emerg_wr` sends its low byte to the output.
    fn write_config(&mut self, offset: u64, data: &[u8]) -> bool {
        if offset == EMERG_WR && data.iter().any(|&byte| byte != 0) {
            let mut out = stdout();
            let _ignore = out.write_all(&data[..1]);
            let _ignore = out.flush();
            console_shows(&data[..1]);
        }
        false
    }

    fn next_input(&self) -> Option<u64> {
        self.input.due()
    }

    /// The device looks at the receive queue itself when input arrives. If the
    /// driver has not set the queue up, it does when the driver notifies it.
    fn arrive(&mut self, now: u64, _ready: &dyn Fn(usize) -> bool) -> Option<usize> {
        let arrived = self.input.arrived(now);
        for bytes in &arrived {
            self.console
                .enqueue_data(&mut bytes.clone())
                .expect("the config check bounds the input");
        }
        (!arrived.is_empty()).then_some(RECEIVEQ)
    }

    fn notify<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        index: usize,
        queue: &mut Queue,
    ) -> InterpResult<'tcx> {
        let console = &mut self.console;
        let indirect = queue.indirect;
        queue.with_ring(this, "virtio-console", |ring, guest| {
            if index != RECEIVEQ && index != TRANSMITQ {
                return Err(format!(
                    "queue {index} is a control queue or belongs to another port, which only exist with VIRTIO_CONSOLE_F_MULTIPORT"
                ));
            }
            let mut used = false;
            // A receive buffer stays available until there is input for it.
            while index == TRANSMITQ || !console.is_input_buffer_empty() {
                let Some(mut chain) = ring.pop_descriptor_chain(guest) else { break };
                let head = chain.head_index();
                if !indirect && uses_indirect(ring, guest, head) {
                    return Err(format!("{NOT_ACCEPTED_INDIRECT}, at {head}"));
                }
                let written = if index == TRANSMITQ {
                    console
                        .process_transmitq_chain(&mut chain)
                        .map_err(|error| format!("the transmit chain at {head}: {error}"))?;
                    0
                } else {
                    console
                        .process_receiveq_chain(&mut chain)
                        .map_err(|error| format!("the receive chain at {head}: {error}"))?
                };
                ring.add_used(guest, head, written)
                    .map_err(|error| format!("returning the chain at {head}: {error}"))?;
                used = true;
            }
            Ok(used)
        })
    }
}
