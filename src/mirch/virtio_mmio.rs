//! The virtio MMIO transport (VIRTIO 1.3, section 4.2.2, the version 2
//! register layout) on the device bus (`bus.rs`), for the devices in
//! `virtio_blk.rs`, `virtio_rng.rs` and `virtio_gpu.rs`.
//!
//! The registers, the status handshake and the queue setup are rust-vmm's
//! `virtio-device` (`VirtioMmioDevice`, `VirtioConfig`), and the queues are its
//! `virtio-queue`. What a driver does that they ignore (a register that does
//! not exist, a 2-byte access to a register, a status change out of order, an
//! invalid queue size) they only log; KMiri reports it (`rvmm_log.rs`). KMiri
//! adds what the libraries leave to the machine:
//!
//! - the bus: an access must be in the window and of an integer type;
//! - the status as QEMU takes it (`write_status`): `FEATURES_OK` stays clear
//!   unless the driver accepted `VIRTIO_F_VERSION_1` and only offered
//!   features, and several bits may be set at once;
//! - when the device acts: on the notification, or `delay` ticks of the
//!   machine's time (`clock.rs`) later, as in `virtio.rs`;
//! - what the device does with the buffers (`VirtioDevice::notify`), with its
//!   DMA through `guest.rs`;
//! - the interrupt line: after the device uses buffers the used-buffer bit of
//!   `InterruptStatus` is set, unless the driver asked for no interrupt
//!   (`VIRTQ_AVAIL_F_NO_INTERRUPT`, which `virtio-queue` does not model, or
//!   the event index, which it does). While a bit is set the transport drives
//!   its interrupt line, to source `irq` of the PLIC (`plic.rs`) or pin `irq`
//!   of the I/O APIC (`ioapic.rs`). Setting a bit, and acknowledging some bits
//!   while others stay set, asserts the line again, as QEMU's
//!   `virtio_mmio_update_irq` does.

use std::borrow::{Borrow, BorrowMut};
use std::sync::atomic::Ordering;

use virtio_device::{
    VirtioConfig, VirtioDeviceActions, VirtioDeviceType, VirtioMmioDevice,
};
use virtio_queue::QueueT;

use super::bus::{Device, DeviceAccess};
use super::guest::Guest;
use super::virtio::{F_EVENT_IDX, F_INDIRECT_DESC, F_VERSION_1, Queue, VirtioDevice, read_u16};
use super::rvmm_log;
use crate::*;

/// The size of the register window: the registers up to 0x100, then the
/// configuration space.
pub const VIRTIO_MMIO_WINDOW: u64 = 0x200;

const INTERRUPT_USED_BUFFER: u8 = 1;
const STATUS_ACKNOWLEDGE: u8 = 1;
const STATUS_DRIVER: u8 = 2;
const STATUS_DRIVER_OK: u8 = 4;
const STATUS_FEATURES_OK: u8 = 8;
const AVAIL_F_NO_INTERRUPT: u16 = 1;
const INTERRUPT_ACK: u64 = 0x064;
const QUEUE_NOTIFY: u64 = 0x050;
const STATUS: u64 = 0x070;

/// What `virtio-device` keeps of a device, and the notifications it passed on.
struct Registers {
    config: VirtioConfig<virtio_queue::Queue>,
    device_id: u32,
    /// The queues the driver notified during the last register write.
    notified: Vec<u16>,
    /// The fresh state a reset returns to.
    initial: (u64, Vec<u32>, Vec<u8>),
}

impl Registers {
    fn new(device: &dyn VirtioDevice) -> Self {
        let initial = (device.features(), device.queue_sizes().to_vec(), device.config_space());
        Registers { config: Self::fresh(&initial), device_id: device.device_id(), notified: Vec::new(), initial }
    }

    fn fresh((features, sizes, space): &(u64, Vec<u32>, Vec<u8>)) -> VirtioConfig<virtio_queue::Queue> {
        let queues = sizes
            .iter()
            .map(|&max| {
                virtio_queue::Queue::new(max as u16)
                    .expect("the maximum size of a virtqueue is a power of 2 up to 32768")
            })
            .collect();
        VirtioConfig::new(*features, queues, space.clone())
    }
}

impl Borrow<VirtioConfig<virtio_queue::Queue>> for Registers {
    fn borrow(&self) -> &VirtioConfig<virtio_queue::Queue> {
        &self.config
    }
}

impl BorrowMut<VirtioConfig<virtio_queue::Queue>> for Registers {
    fn borrow_mut(&mut self) -> &mut VirtioConfig<virtio_queue::Queue> {
        &mut self.config
    }
}

impl VirtioDeviceType for Registers {
    fn device_type(&self) -> u32 {
        self.device_id
    }
}

impl VirtioDeviceActions for Registers {
    type E = ();

    fn activate(&mut self) -> Result<(), ()> {
        Ok(())
    }

    /// The driver wrote 0 to the status: everything starts over.
    fn reset(&mut self) -> Result<(), ()> {
        self.config = Self::fresh(&self.initial);
        Ok(())
    }
}

impl VirtioMmioDevice for Registers {
    fn queue_notify(&mut self, val: u32) {
        self.notified.push(val as u16);
    }
}

pub struct VirtioMmio {
    base_addr: u64,
    irq: Option<u32>,
    label: String,
    /// Ticks from a notification to the device acting on the queue.
    delay: u64,
    registers: Registers,
    device: Box<dyn VirtioDevice>,
    /// For each queue, when the device acts on it after a notification.
    due: Vec<Option<u64>>,
    /// The assertions of the interrupt line so far (`Device::irq_asserts`).
    asserts: u64,
}

impl VirtioMmio {
    pub fn new(
        base_addr: u64,
        irq: Option<u32>,
        delay: u64,
        device: Box<dyn VirtioDevice>,
    ) -> Self {
        rvmm_log::install();
        let registers = Registers::new(&*device);
        let due = vec![None; registers.config.queues.len()];
        VirtioMmio {
            base_addr,
            irq,
            label: format!("virtio-mmio at {base_addr:#x}"),
            delay,
            registers,
            device,
            due,
            asserts: 0,
        }
    }

    fn interrupt_status(&self) -> u8 {
        self.registers.config.interrupt_status.load(Ordering::SeqCst)
    }

    /// The driver wrote `value`, not 0, to the status.
    ///
    /// - The driver must accept `VIRTIO_F_VERSION_1` and only offered
    ///   features, or `FEATURES_OK` stays clear, as on QEMU (section 3.1.1);
    ///   `virtio-device` would take a legacy driver, and would only log
    ///   unoffered features. A feature the device offers as on QEMU but KMiri
    ///   does not model is reported when the driver accepts it.
    /// - QEMU takes a status that sets several bits at once (Asterinas's test
    ///   drivers write `ACKNOWLEDGE | DRIVER`); `virtio-device` takes one step
    ///   at a time. The bits the driver adds are handed to it one by one, in
    ///   the order of section 3.1.1.
    fn write_status<'tcx>(&mut self, mut value: u8, size: usize) -> InterpResult<'tcx> {
        let old = self.registers.config.device_status;
        if value & STATUS_FEATURES_OK != 0 && old & STATUS_FEATURES_OK == 0 {
            let accepted = self.registers.config.driver_features;
            let unmodelled = accepted & !self.device.modelled_features();
            if accepted & !self.device.features() != 0 || accepted & F_VERSION_1 == 0 {
                value &= !STATUS_FEATURES_OK;
            } else if unmodelled != 0 {
                throw_unsup_format!(
                    "{}: the driver accepted features {unmodelled:#x}, which the device offers as on QEMU but KMiri does not model",
                    self.label
                );
            }
        }
        let mut steps = Vec::new();
        if value & old == old {
            let mut now = old;
            for bit in [STATUS_ACKNOWLEDGE, STATUS_DRIVER, STATUS_FEATURES_OK, STATUS_DRIVER_OK] {
                if value & bit != 0 && now & bit == 0 {
                    now |= bit;
                    steps.push(now);
                }
            }
            if now != value {
                steps.push(value);
            }
        } else {
            steps.push(value);
        }
        for step in steps {
            let mut data = vec![0u8; size];
            data[0] = step;
            self.registers.write(STATUS, &data);
            rvmm_log::check(&self.label)?;
        }
        interp_ok(())
    }

    /// The device used buffers and the driver wants to hear of it.
    fn raise(&mut self) {
        self.registers.config.interrupt_status.fetch_or(INTERRUPT_USED_BUFFER, Ordering::SeqCst);
        self.asserts += 1;
    }

    /// The driver notified queue `index`.
    fn notify<'tcx>(&mut self, this: &mut MiriInterpCx<'tcx>, index: usize) -> InterpResult<'tcx> {
        if self.delay == 0 {
            return self.act(this, index);
        }
        if let Some(due) = self.due.get_mut(index) {
            due.get_or_insert(this.machine.time_now().saturating_add(self.delay));
        }
        interp_ok(())
    }

    /// The device uses the buffers available in queue `index`, and interrupts
    /// if it used some and the driver wants to hear of it.
    fn act<'tcx>(&mut self, this: &mut MiriInterpCx<'tcx>, index: usize) -> InterpResult<'tcx> {
        let driver_ok = self.registers.config.device_status & STATUS_DRIVER_OK != 0;
        let event_idx = self.registers.config.driver_features & F_EVENT_IDX != 0;
        let Some(slot) = self.registers.config.queues.get_mut(index) else {
            return interp_ok(());
        };
        if !driver_ok || !slot.ready() {
            return interp_ok(());
        }
        let max = slot.max_size();
        let ring = std::mem::replace(slot, virtio_queue::Queue::new(max).unwrap());
        let mut queue = Queue::from_ring(ring);
        queue.indirect = self.registers.config.driver_features & F_INDIRECT_DESC != 0;
        let result = self.device.notify(this, index, &mut queue).report_err();
        let used = queue.take_used();
        let mut ring = queue.into_ring();
        if let Err(error) = result {
            self.registers.config.queues[index] = ring;
            return Err(error).into();
        }
        let wants = if !used {
            false
        } else if event_idx {
            let guest = Guest::new(this);
            let wants = ring.needs_notification(&guest);
            guest.finish()?;
            match wants {
                Ok(wants) => wants,
                Err(error) => throw_unsup_format!("{}: the used event: {error}", self.label),
            }
        } else {
            read_u16(this, ring.avail_ring())? & AVAIL_F_NO_INTERRUPT == 0
        };
        self.registers.config.queues[index] = ring;
        if wants {
            self.raise();
        }
        interp_ok(())
    }
}

impl Device for VirtioMmio {
    fn window(&self) -> (u64, u64) {
        (self.base_addr, VIRTIO_MMIO_WINDOW)
    }

    fn access<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        access: &DeviceAccess<'tcx>,
        value: Option<u64>,
    ) -> InterpResult<'tcx, u64> {
        let (addr, size) = (access.paddr, access.size);
        if addr < self.base_addr || access.end() > self.base_addr + VIRTIO_MMIO_WINDOW || size > 8 {
            throw_unsup_format!(
                "{}: a {size}-byte access at {addr:#x} crosses the edge of its registers",
                self.label
            );
        }
        if let Some(ty) = access.ty
            && !ty.is_integral()
        {
            throw_unsup_format!(
                "{}: a volatile access of type `{ty}` at {addr:#x}; only integer accesses are modelled",
                self.label
            );
        }
        let offset = addr - self.base_addr;
        let mut data = vec![0u8; size as usize];
        match value {
            None => {
                self.registers.read(offset, &mut data);
                rvmm_log::check(&self.label)?;
                let mut bytes = [0u8; 8];
                bytes[..data.len()].copy_from_slice(&data);
                interp_ok(u64::from_le_bytes(bytes))
            }
            Some(value) => {
                data.copy_from_slice(&value.to_le_bytes()[..size as usize]);
                if offset == STATUS && value != 0 {
                    self.write_status(value as u8, size as usize)?;
                    return interp_ok(0);
                }
                let before = self.interrupt_status();
                self.registers.write(offset, &data);
                rvmm_log::check(&self.label)?;
                if offset == INTERRUPT_ACK && before != 0 && self.interrupt_status() != 0 {
                    // QEMU sets the line to whether a bit is still set: a bit
                    // left set asserts it again.
                    self.asserts += 1;
                }
                if offset == STATUS && value == 0 {
                    self.device.reset();
                    self.due.fill(None);
                }
                if offset == QUEUE_NOTIFY {
                    for index in std::mem::take(&mut self.registers.notified) {
                        self.notify(this, usize::from(index))?;
                    }
                }
                interp_ok(0)
            }
        }
    }

    /// The interrupt line, if it is connected and high.
    fn raised_irq(&self) -> Option<u32> {
        self.irq.filter(|_| self.interrupt_status() != 0)
    }

    fn irq_line(&self) -> Option<u32> {
        self.irq
    }

    fn irq_asserts(&self) -> u64 {
        self.asserts
    }

    fn next_event(&self) -> Option<u64> {
        self.due.iter().flatten().copied().min()
    }

    fn advance<'tcx>(&mut self, this: &mut MiriInterpCx<'tcx>, now: u64) -> InterpResult<'tcx> {
        for index in 0..self.due.len() {
            if self.due[index].is_some_and(|due| due <= now) {
                self.due[index] = None;
                self.act(this, index)?;
            }
        }
        interp_ok(())
    }
}
