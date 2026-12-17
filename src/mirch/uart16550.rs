//! A 16550-compatible UART at the address that `[[uart16550]]` in the KMiri
//! config gives, on the device bus (`bus.rs`).
//!
//! Without an MMU a kernel reaches device registers by plain volatile
//! accesses to their physical address. The memory under the register window is
//! an ordinary allocation (a `[[kalloc]]` entry), so references to the
//! register block stay valid; the volatile accesses inside the window go to
//! this model instead of that memory.
//!
//! The registers are rust-vmm's `vm-superio` `Serial` (the 16550A of
//! Firecracker), with two fixes that make it follow the 16550 datasheet
//! (PC16550D): IIR identifies only the highest priority interrupt pending and
//! reading it clears only "transmit holding register empty"; and FCR enables
//! the FIFOs (off at reset), clears them and sets the receive trigger level,
//! below which received data raises the character timeout interrupt. A byte
//! written to THR goes to standard output at once. KMiri adds:
//!
//! - two more things in which `Serial` differs from QEMU's `hw/char/serial.c`,
//!   found by running the same accesses on QEMU (`dev/qemu-reference/uart16550`,
//!   `tests/pass/kmiri/qemu-ref-uart16550.rs`): the line control register is
//!   0 at reset (`Serial` starts with 8N1, 0x03), and the modem control
//!   register keeps only its low five bits;
//! - the bus: register `n` is at offset `n << reg_shift`; an access may be up
//!   to `1 << reg_shift` bytes wide, of an integer type, and uses its low 8
//!   bits;
//! - the input: the `[[uart16550.input]]` entries of the config, in order. The
//!   bytes of an entry arrive `delay` ticks of the machine's time (`clock.rs`)
//!   after the UART has sent its `after` text since the previous entry arrived
//!   (`after` empty: from then on), and enter the receive FIFO while it has
//!   room;
//! - the interrupt line: high while `Serial` has an enabled interrupt pending,
//!   to source `irq` of the PLIC (`plic.rs`) if the config names one. The UART
//!   asserts the line (`Device::irq_asserts`) when it rises and, while it is
//!   high, wherever QEMU's `serial.c` works the line out anew
//!   (`serial_update_irq`): when a byte arrives, and after a read of the
//!   receive buffer, a write of the transmit holding register, a write that
//!   changes the interrupt enable register, a write of the FIFO control
//!   register, a read of the interrupt identification register that says
//!   "transmit holding register empty", and a read of the line or modem status
//!   that clears something.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::Write;
use std::rc::Rc;

use serde::Deserialize;
use vm_superio::serial::{NoEvents, SerialState};
use vm_superio::{Serial, Trigger};

use super::bus::{Device, DeviceAccess};
use crate::*;

/// `[[uart16550]]` in the KMiri config.
#[derive(Clone, Debug, Deserialize)]
pub struct Uart16550ConfigToml {
    /// Physical address of register 0, for a UART on the memory bus.
    #[serde(default)]
    pub base_addr: u64,
    /// I/O port of register 0, for a UART on the x86 port bus (COM1 is at
    /// 0x3f8); register `n` is then at port `port_base + n`, and the UART has
    /// no memory window.
    #[serde(default)]
    pub port_base: Option<u16>,
    /// Register `n` is at `base_addr + (n << reg_shift)`.
    #[serde(default)]
    pub reg_shift: u32,
    /// The PLIC source that the UART's interrupt line is wired to, if any.
    #[serde(default)]
    pub irq: Option<u32>,
    /// What the UART receives.
    #[serde(default)]
    pub input: Vec<Uart16550InputToml>,
}

/// `[[uart16550.input]]` in the KMiri config: bytes that arrive `delay`
/// ticks of the machine's time (`clock.rs`) after the UART has sent `after`.
#[derive(Clone, Debug, Deserialize)]
pub struct Uart16550InputToml {
    #[serde(default)]
    pub after: String,
    #[serde(default)]
    pub delay: u64,
    pub bytes: String,
}

/// The interrupts that `Serial` keeps pending: received data (available or
/// character timeout) and transmit holding register empty. It keeps only
/// enabled ones.
const IIR_PENDING: u8 = 0x06;
/// The modem control register.
const MCR: u8 = 4;
/// The divisor latch access bit of the line control register.
const LCR_DLAB: u8 = 0x80;

/// The interrupt line is read from IIR, so the trigger does nothing.
pub struct Line;

impl Trigger for Line {
    type E = ();
    fn trigger(&self) -> Result<(), ()> {
        Ok(())
    }
}

/// Standard output, keeping what was sent since the last input entry arrived.
pub struct Out {
    sent: Rc<RefCell<Vec<u8>>>,
}

impl Write for Out {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.sent.borrow_mut().extend_from_slice(buf);
        super::console_output::console_shows(buf);
        let mut stdout = std::io::stdout();
        let _ignore = stdout.write_all(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        std::io::stdout().flush()
    }
}

pub struct Uart16550 {
    base_addr: u64,
    port_base: Option<u16>,
    reg_shift: u32,
    irq: Option<u32>,
    serial: Serial<Line, NoEvents, Out>,
    /// The input entries whose bytes have not arrived.
    input: VecDeque<Uart16550InputToml>,
    /// The bytes sent since the previous entry arrived.
    sent: Rc<RefCell<Vec<u8>>>,
    /// The entry whose `after` has been sent, with the time at which its
    /// bytes arrive.
    scheduled: Option<(u64, Vec<u8>)>,
    /// The time the model has been brought up to (`Device::advance`).
    now: u64,
    /// Arrived bytes that the receiver has not taken yet.
    arrived: VecDeque<u8>,
    /// The interrupt line, as of the last access or delivery.
    line: bool,
    /// The assertions of the interrupt line so far (`Device::irq_asserts`).
    asserts: u64,
}

impl Uart16550 {
    pub fn new(config: &Uart16550ConfigToml) -> Self {
        let sent = Rc::new(RefCell::new(Vec::new()));
        let mut uart = Self {
            base_addr: config.base_addr,
            port_base: config.port_base,
            reg_shift: config.reg_shift,
            irq: config.irq,
            serial: Serial::from_state(
                &SerialState { line_control: 0, ..SerialState::default() },
                Line,
                NoEvents,
                Out { sent: sent.clone() },
            )
            .expect("the state is the default one but for the line control register"),
            input: config.input.iter().cloned().collect(),
            sent,
            scheduled: None,
            now: 0,
            arrived: VecDeque::new(),
            line: false,
            asserts: 0,
        };
        uart.deliver(false);
        uart
    }

    /// The register at `addr` if an access of `size` bytes there lies in the
    /// window. An access that overlaps the window without fitting one register
    /// is reported.
    fn register<'tcx>(&self, addr: u64, size: u64) -> InterpResult<'tcx, Option<u64>> {
        let end = addr.saturating_add(size);
        if end <= self.base_addr || addr >= self.base_addr + (8 << self.reg_shift) {
            return interp_ok(None);
        }
        let offset = addr.wrapping_sub(self.base_addr);
        let stride = 1u64 << self.reg_shift;
        if addr < self.base_addr || !offset.is_multiple_of(stride) || size > stride {
            throw_unsup_format!(
                "16550 UART at {:#x}: a {size}-byte access at {addr:#x} does not fit one register",
                self.base_addr
            );
        }
        interp_ok(Some(offset >> self.reg_shift))
    }

    /// Schedules the entries whose `after` has been sent, lets those due by
    /// `now` arrive, and moves arrived bytes into the receive FIFO while it
    /// has room. Then the interrupt line: asserted if it rises, or if it is
    /// high and QEMU works it out anew here (`update`, or a byte arrived).
    fn deliver(&mut self, update: bool) {
        let now = self.now;
        loop {
            if let Some((due, _)) = &self.scheduled {
                if *due > now {
                    break;
                }
                let (_, bytes) = self.scheduled.take().unwrap();
                self.arrived.extend(bytes);
                self.sent.borrow_mut().clear();
                continue;
            }
            let Some(entry) = self.input.front() else { break };
            if !self.sent.borrow().ends_with(entry.after.as_bytes()) {
                break;
            }
            let entry = self.input.pop_front().unwrap();
            self.scheduled = Some((now.saturating_add(entry.delay), entry.bytes.into_bytes()));
        }
        let room = self.serial.fifo_capacity().min(self.arrived.len());
        if room > 0 {
            let bytes: Vec<u8> = self.arrived.drain(..room).collect();
            let _taken = self.serial.enqueue_raw_bytes(&bytes);
        }
        let line = self.serial.state().interrupt_identification & IIR_PENDING != 0;
        if line && (!self.line || update || room > 0) {
            self.asserts += 1;
        }
        self.line = line;
    }
}

impl Uart16550 {
    /// A load (if `value` is `None`) or a store of register `reg`.
    fn reg_access<'tcx>(&mut self, reg: u8, value: Option<u64>) -> InterpResult<'tcx, u64> {
        let state = self.serial.state();
        let divisor_latch = state.line_control & LCR_DLAB != 0;
        let read = match value {
            None => u64::from(self.serial.read(reg)),
            Some(value) => {
                // The modem control register has five bits.
                let value = if reg == MCR { value & 0x1f } else { value };
                if let Err(error) = self.serial.write(reg, value as u8) {
                    throw_unsup_format!("16550 UART at {:#x}: {error:?}", self.base_addr);
                }
                let keep = self.input.front().map_or(0, |entry| entry.after.len());
                let mut sent = self.sent.borrow_mut();
                let excess = sent.len().saturating_sub(keep);
                sent.drain(..excess);
                0
            }
        };
        // Where QEMU's `serial_ioport_read` and `serial_ioport_write` call
        // `serial_update_irq`.
        let update = match (reg, value) {
            (0, _) => !divisor_latch,
            (1, Some(value)) => !divisor_latch && (value as u8 ^ state.interrupt_enable) & 0x0f != 0,
            (2, Some(_)) => true,
            (2, None) => read & 0x06 == 0x02,
            (5, None) => read & 0x12 != 0,
            (6, None) => read & 0x0f != 0,
            _ => false,
        };
        self.deliver(update);
        interp_ok(read)
    }
}

impl Device for Uart16550 {
    fn window(&self) -> (u64, u64) {
        if self.port_base.is_some() {
            return (0, 0);
        }
        (self.base_addr, 8 << self.reg_shift)
    }

    fn port_ranges(&self) -> Vec<(u16, u16)> {
        self.port_base.map(|base| vec![(base, 8)]).unwrap_or_default()
    }

    fn port_access<'tcx>(
        &mut self,
        _this: &mut MiriInterpCx<'tcx>,
        port: u16,
        size: u64,
        value: Option<u32>,
    ) -> InterpResult<'tcx, u32> {
        let base = self.port_base.unwrap();
        if size != 1 || port < base {
            throw_unsup_format!(
                "16550 UART at port {base:#x}: a {size}-byte access at port {port:#x} does not fit one register"
            );
        }
        let read = self.reg_access((port - base) as u8, value.map(u64::from))?;
        interp_ok(read as u32)
    }

    fn access<'tcx>(
        &mut self,
        _this: &mut MiriInterpCx<'tcx>,
        access: &DeviceAccess<'tcx>,
        value: Option<u64>,
    ) -> InterpResult<'tcx, u64> {
        let addr = access.paddr;
        let reg = self.register(addr, access.size)?.unwrap() as u8;
        if let Some(ty) = access.ty
            && !ty.is_integral()
        {
            throw_unsup_format!(
                "16550 UART at {:#x}: a volatile access of type `{ty}` at {addr:#x}; only integer accesses are modelled",
                self.base_addr
            );
        }
        self.reg_access(reg, value)
    }

    /// The PLIC source of the interrupt line, if it is connected.
    fn irq_line(&self) -> Option<u32> {
        self.irq
    }

    fn irq_asserts(&self) -> u64 {
        self.asserts
    }

    fn next_event(&self) -> Option<u64> {
        self.scheduled.as_ref().map(|&(due, _)| due)
    }

    fn advance<'tcx>(&mut self, _this: &mut MiriInterpCx<'tcx>, now: u64) -> InterpResult<'tcx> {
        self.now = now;
        self.deliver(false);
        interp_ok(())
    }
}
