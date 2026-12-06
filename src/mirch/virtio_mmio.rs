//! The virtio MMIO transport (VIRTIO 1.3, section 4.2.2, the version 2
//! register layout) and split virtqueues (section 2.7), on the device bus
//! (`bus.rs`), for the devices in `virtio_blk.rs` and `virtio_rng.rs`.
//!
//! The registers behave as in QEMU's `hw/virtio/virtio-mmio.c` (non-legacy):
//! the device features are what the device offers; a queue's `QueueNumMax`
//! is its maximum size and its size starts there; `QueueNum`, `QueueReady`
//! and the queue addresses apply to the queue `QueueSel` selects; writing 0
//! to `Status` resets the device. The driver must accept `VIRTIO_F_VERSION_1`
//! and only offered features, or `FEATURES_OK` stays clear (section 3.1.1); a
//! feature the device offers but KMiri does not model (indirect descriptors,
//! the event index, queue reset) is reported when the driver accepts it.
//! Registers are accessed 4 bytes at a time; the configuration space from
//! 0x100 is the device's. Other registers (shared memory, queue reset) are
//! not modelled and are reported.
//!
//! The device acts on buffers when the driver notifies their queue. With a
//! `delay` of 0 the notifying write returns once the device has used every
//! buffer it can, as a device as fast as can be would. With a `delay` of `d`
//! the write returns at once and the device uses the buffers `d` ticks of the
//! machine's time (`clock.rs`) later, as a device that works on its own does:
//! whatever the driver has made available by then, on the CPU thread that is
//! active then. Further notifications before then change nothing. Every
//! access it makes to the rings and the buffers is a DMA access (`dma.rs`).
//! After using buffers it sets the
//! used-buffer bit of `InterruptStatus`, unless the driver set
//! `VIRTQ_AVAIL_F_NO_INTERRUPT` (section 2.7.10); `InterruptACK` clears bits.
//! While a bit is set the transport drives its interrupt line, which goes to
//! source `irq` of the PLIC (`plic.rs`) or pin `irq` of the I/O APIC
//! (`ioapic.rs`) if the config names one; otherwise a driver can only poll.
//! Setting a bit, and acknowledging some bits while others stay set, asserts
//! the line again, as QEMU's `virtio_mmio_update_irq` does.

use super::bus::{Device, DeviceAccess};
use super::dma::{device_read, device_write};
use crate::*;

/// The size of the register window: the registers up to 0x100, then the
/// configuration space.
pub const VIRTIO_MMIO_WINDOW: u64 = 0x200;

const MAGIC_VALUE: u32 = 0x7472_6976;
const VERSION: u32 = 2;
/// QEMU's vendor ID, as on QEMU's virtio-mmio devices.
const VENDOR_ID: u32 = 0x554d_4551;
pub const F_INDIRECT_DESC: u64 = 1 << 28;
pub const F_EVENT_IDX: u64 = 1 << 29;
pub const F_VERSION_1: u64 = 1 << 32;
pub const F_RING_RESET: u64 = 1 << 40;
const STATUS_DRIVER_OK: u32 = 4;
const STATUS_FEATURES_OK: u32 = 8;
const DESC_F_NEXT: u16 = 1;
const DESC_F_WRITE: u16 = 2;
const DESC_F_INDIRECT: u16 = 4;
const AVAIL_F_NO_INTERRUPT: u16 = 1;
const INTERRUPT_USED_BUFFER: u32 = 1;

/// A device on the virtio MMIO transport.
pub trait VirtioDevice {
    fn device_id(&self) -> u32;
    /// The features the device offers.
    fn features(&self) -> u64;
    /// The offered features KMiri models: the driver may accept these.
    fn modelled_features(&self) -> u64 {
        F_VERSION_1
    }
    /// The maximum size of each of the device's queues.
    fn queue_sizes(&self) -> &'static [u32];
    /// A read of `size` bytes at `offset` in the configuration space.
    fn read_config(&self, offset: u64, size: u64) -> u64;
    /// Called when the driver resets the device.
    fn reset(&mut self) {}
    /// Uses the buffers the driver has made available in queue `index`.
    fn notify<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        index: usize,
        queue: &mut Queue,
    ) -> InterpResult<'tcx>;
}

/// A split virtqueue.
pub struct Queue {
    max: u32,
    num: u32,
    ready: bool,
    desc: u64,
    driver: u64,
    device: u64,
    /// The next entry of the available ring to use.
    last_avail: u16,
    /// The index of the next entry of the used ring to fill.
    used_idx: u16,
    /// Buffers have been used since the transport last looked.
    used_some: bool,
    /// The time at which the device acts on the queue, after a notification
    /// with a delay.
    due: Option<u64>,
}

pub struct Desc {
    pub addr: u64,
    pub len: u32,
}

/// A descriptor chain: the device-readable buffers, then the device-writable
/// ones.
pub struct Chain {
    pub head: u16,
    pub readable: Vec<Desc>,
    pub writable: Vec<Desc>,
}

impl Queue {
    fn new(max: u32) -> Self {
        Queue {
            max,
            num: max,
            ready: false,
            desc: 0,
            driver: 0,
            device: 0,
            last_avail: 0,
            used_idx: 0,
            used_some: false,
            due: None,
        }
    }

    /// The next available descriptor chain, if any.
    pub fn pop<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
    ) -> InterpResult<'tcx, Option<Chain>> {
        if read_u16(this, self.driver + 2)? == self.last_avail {
            return interp_ok(None);
        }
        let num = self.num;
        let slot = u64::from(u32::from(self.last_avail) % num);
        let head = read_u16(this, self.driver + 4 + 2 * slot)?;
        self.last_avail = self.last_avail.wrapping_add(1);
        let mut chain = Chain { head, readable: Vec::new(), writable: Vec::new() };
        let mut index = head;
        loop {
            if u32::from(index) >= num
                || (chain.readable.len() + chain.writable.len()) as u32 == num
            {
                throw_unsup_format!("virtio-mmio: malformed descriptor chain at {head}");
            }
            let raw = device_read(this, self.desc + 16 * u64::from(index), 16)?;
            let desc = Desc {
                addr: u64::from_le_bytes(raw[0..8].try_into().unwrap()),
                len: u32::from_le_bytes(raw[8..12].try_into().unwrap()),
            };
            let flags = u16::from_le_bytes(raw[12..14].try_into().unwrap());
            if flags & DESC_F_INDIRECT != 0 {
                throw_unsup_format!("virtio-mmio: indirect descriptors are not modelled");
            }
            if flags & DESC_F_WRITE != 0 {
                chain.writable.push(desc);
            } else if chain.writable.is_empty() {
                chain.readable.push(desc);
            } else {
                throw_unsup_format!(
                    "virtio-mmio: a device-readable descriptor follows a writable one"
                );
            }
            if flags & DESC_F_NEXT == 0 {
                break;
            }
            index = u16::from_le_bytes(raw[14..16].try_into().unwrap());
        }
        interp_ok(Some(chain))
    }

    /// Returns the chain starting at `head` to the driver, with `written`
    /// bytes written to its device-writable buffers.
    pub fn push<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        head: u16,
        written: u32,
    ) -> InterpResult<'tcx> {
        let slot = u64::from(u32::from(self.used_idx) % self.num);
        let mut elem = u32::from(head).to_le_bytes().to_vec();
        elem.extend(written.to_le_bytes());
        device_write(this, self.device + 4 + 8 * slot, &elem)?;
        self.used_idx = self.used_idx.wrapping_add(1);
        device_write(this, self.device + 2, &self.used_idx.to_le_bytes())?;
        self.used_some = true;
        interp_ok(())
    }
}

pub struct VirtioMmio {
    base_addr: u64,
    irq: Option<u32>,
    /// Ticks from a notification to the device acting on the queue.
    delay: u64,
    status: u32,
    device_features_sel: u32,
    driver_features: u64,
    driver_features_sel: u32,
    queue_sel: u32,
    queues: Vec<Queue>,
    interrupt_status: u32,
    /// The assertions of the interrupt line so far (`Device::irq_asserts`).
    asserts: u64,
    device: Box<dyn VirtioDevice>,
}

impl VirtioMmio {
    pub fn new(
        base_addr: u64,
        irq: Option<u32>,
        delay: u64,
        device: Box<dyn VirtioDevice>,
    ) -> Self {
        let queues = device.queue_sizes().iter().map(|&max| Queue::new(max)).collect();
        VirtioMmio {
            base_addr,
            irq,
            delay,
            status: 0,
            device_features_sel: 0,
            driver_features: 0,
            driver_features_sel: 0,
            queue_sel: 0,
            queues,
            interrupt_status: 0,
            asserts: 0,
            device,
        }
    }

    fn reset(&mut self) {
        self.status = 0;
        self.device_features_sel = 0;
        self.driver_features = 0;
        self.driver_features_sel = 0;
        self.queue_sel = 0;
        for queue in &mut self.queues {
            *queue = Queue::new(queue.max);
        }
        self.interrupt_status = 0;
        self.device.reset();
    }

    fn selected(&mut self) -> Option<&mut Queue> {
        self.queues.get_mut(self.queue_sel as usize)
    }

    fn read_register<'tcx>(&mut self, offset: u64, size: u64) -> InterpResult<'tcx, u64> {
        if offset >= 0x100 {
            return interp_ok(self.device.read_config(offset - 0x100, size));
        }
        if size != 4 {
            throw_unsup_format!(
                "virtio-mmio at {:#x}: {size}-byte read of register {offset:#x}",
                self.base_addr
            );
        }
        let value = match offset {
            0x000 => MAGIC_VALUE,
            0x004 => VERSION,
            0x008 => self.device.device_id(),
            0x00c => VENDOR_ID,
            0x010 =>
                match self.device_features_sel {
                    0 => self.device.features() as u32,
                    1 => (self.device.features() >> 32) as u32,
                    _ => 0,
                },
            0x034 => self.selected().map_or(0, |queue| queue.max),
            0x044 => u32::from(self.selected().is_some_and(|queue| queue.ready)),
            0x060 => self.interrupt_status,
            0x070 => self.status,
            // ConfigGeneration: the configuration space never changes.
            0x0fc => 0,
            _ =>
                throw_unsup_format!(
                    "virtio-mmio at {:#x}: read of register {offset:#x}",
                    self.base_addr
                ),
        };
        interp_ok(u64::from(value))
    }

    fn write_register<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        offset: u64,
        size: u64,
        value: u64,
    ) -> InterpResult<'tcx> {
        let base_addr = self.base_addr;
        if offset >= 0x100 {
            // The configuration fields of the devices are read-only.
            return interp_ok(());
        }
        if size != 4 {
            throw_unsup_format!(
                "virtio-mmio at {base_addr:#x}: {size}-byte write of register {offset:#x}"
            );
        }
        let value = value as u32;
        let set_low = |field: &mut u64| *field = *field & !0xffff_ffff | u64::from(value);
        let set_high = |field: &mut u64| *field = *field & 0xffff_ffff | u64::from(value) << 32;
        match offset {
            0x014 => self.device_features_sel = value,
            0x020 =>
                match self.driver_features_sel {
                    0 => set_low(&mut self.driver_features),
                    1 => set_high(&mut self.driver_features),
                    _ => {}
                },
            0x024 => self.driver_features_sel = value,
            0x030 => self.queue_sel = value,
            0x038 =>
                if let Some(queue) = self.selected() {
                    if value == 0 || value > queue.max || !value.is_power_of_two() {
                        throw_unsup_format!(
                            "virtio-mmio at {base_addr:#x}: queue size {value} (at most {})",
                            queue.max
                        );
                    }
                    queue.num = value;
                },
            0x044 =>
                if let Some(queue) = self.selected() {
                    queue.ready = value & 1 != 0;
                },
            0x050 => self.notify(this, value as usize)?,
            0x064 => {
                self.interrupt_status &= !value;
                // QEMU sets the line to whether a bit is still set: a bit left
                // set asserts it again.
                if self.interrupt_status != 0 {
                    self.asserts += 1;
                }
            }
            0x070 =>
                if value == 0 {
                    self.reset();
                } else {
                    self.set_status(value)?;
                },
            0x080 | 0x084 | 0x090 | 0x094 | 0x0a0 | 0x0a4 =>
                if let Some(queue) = self.selected() {
                    let field = match offset & !4 {
                        0x080 => &mut queue.desc,
                        0x090 => &mut queue.driver,
                        _ => &mut queue.device,
                    };
                    if offset & 4 == 0 { set_low(field) } else { set_high(field) }
                },
            _ =>
                throw_unsup_format!("virtio-mmio at {base_addr:#x}: write of register {offset:#x}"),
        }
        interp_ok(())
    }

    fn set_status<'tcx>(&mut self, mut value: u32) -> InterpResult<'tcx> {
        if value & STATUS_FEATURES_OK != 0 && self.status & STATUS_FEATURES_OK == 0 {
            let accepted = self.driver_features;
            let unmodelled = accepted & !self.device.modelled_features();
            if accepted & !self.device.features() != 0 || accepted & F_VERSION_1 == 0 {
                value &= !STATUS_FEATURES_OK;
            } else if unmodelled != 0 {
                throw_unsup_format!(
                    "virtio-mmio at {:#x}: the driver accepted features {unmodelled:#x}, which the device offers as on QEMU but KMiri does not model",
                    self.base_addr
                );
            }
        }
        if value & STATUS_DRIVER_OK != 0 && value & STATUS_FEATURES_OK == 0 {
            throw_unsup_format!(
                "virtio-mmio at {:#x}: DRIVER_OK set without FEATURES_OK",
                self.base_addr
            );
        }
        self.status = value;
        interp_ok(())
    }

    /// The driver notified queue `index`.
    fn notify<'tcx>(&mut self, this: &mut MiriInterpCx<'tcx>, index: usize) -> InterpResult<'tcx> {
        if self.delay == 0 {
            return self.act(this, index);
        }
        if let Some(queue) = self.queues.get_mut(index) {
            let due = this.machine.time_now().saturating_add(self.delay);
            queue.due.get_or_insert(due);
        }
        interp_ok(())
    }

    /// The device uses the buffers available in queue `index`.
    fn act<'tcx>(&mut self, this: &mut MiriInterpCx<'tcx>, index: usize) -> InterpResult<'tcx> {
        let driver_ok = self.status & STATUS_DRIVER_OK != 0;
        let Some(queue) = self.queues.get_mut(index) else {
            return interp_ok(());
        };
        if !driver_ok || !queue.ready {
            return interp_ok(());
        }
        self.device.notify(this, index, queue)?;
        if std::mem::take(&mut queue.used_some)
            && read_u16(this, queue.driver)? & AVAIL_F_NO_INTERRUPT == 0
        {
            self.interrupt_status |= INTERRUPT_USED_BUFFER;
            self.asserts += 1;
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
        if addr < self.base_addr || access.end() > self.base_addr + VIRTIO_MMIO_WINDOW {
            throw_unsup_format!(
                "virtio-mmio at {:#x}: a {size}-byte access at {addr:#x} crosses the edge of its registers",
                self.base_addr
            );
        }
        if let Some(ty) = access.ty
            && !ty.is_integral()
        {
            throw_unsup_format!(
                "virtio-mmio at {:#x}: a volatile access of type `{ty}` at {addr:#x}; only integer accesses are modelled",
                self.base_addr
            );
        }
        let offset = addr - self.base_addr;
        match value {
            None => self.read_register(offset, size),
            Some(value) => {
                self.write_register(this, offset, size, value)?;
                interp_ok(0)
            }
        }
    }

    /// The interrupt line, if it is connected and high.
    fn raised_irq(&self) -> Option<u32> {
        self.irq.filter(|_| self.interrupt_status != 0)
    }

    fn irq_line(&self) -> Option<u32> {
        self.irq
    }

    fn irq_asserts(&self) -> u64 {
        self.asserts
    }

    fn next_event(&self) -> Option<u64> {
        self.queues.iter().filter_map(|queue| queue.due).min()
    }

    fn advance<'tcx>(&mut self, this: &mut MiriInterpCx<'tcx>, now: u64) -> InterpResult<'tcx> {
        for index in 0..self.queues.len() {
            if self.queues[index].due.is_some_and(|due| due <= now) {
                self.queues[index].due = None;
                self.act(this, index)?;
            }
        }
        interp_ok(())
    }
}

fn read_u16<'tcx>(this: &mut MiriInterpCx<'tcx>, paddr: u64) -> InterpResult<'tcx, u16> {
    let bytes = device_read(this, paddr, 2)?;
    interp_ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}
