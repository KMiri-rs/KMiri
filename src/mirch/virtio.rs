//! The parts of a virtio device that do not depend on how it is attached to
//! the machine: the split virtqueues (VIRTIO 1.3, section 2.7), the status
//! and feature handshake (section 3.1.1), and the way the device acts on the
//! buffers the driver makes available. A transport puts them behind its
//! registers: the MMIO one in `virtio_mmio.rs`, the PCI one in `virtio_pci.rs`.
//!
//! The device acts on buffers when the driver notifies their queue. With a
//! `delay` of 0 the notification returns once the device has used every
//! buffer it can, as a device as fast as can be would. With a `delay` of `d`
//! it returns at once and the device uses the buffers `d` ticks of the
//! machine's time (`clock.rs`) later, as a device that works on its own does:
//! whatever the driver has made available by then, on the CPU thread that is
//! active then. Further notifications before then change nothing. Every
//! access it makes to the rings and the buffers is a DMA access (`dma.rs`).
//! After using buffers the core reports that the device should interrupt,
//! unless the driver set `VIRTQ_AVAIL_F_NO_INTERRUPT` (section 2.7.10).

use super::dma::{device_read, device_write};
use crate::*;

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

/// A virtio device, behind a transport.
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
    pub(super) max: u32,
    pub(super) num: u32,
    pub(super) ready: bool,
    pub(super) desc: u64,
    pub(super) driver: u64,
    pub(super) device: u64,
    /// The next entry of the available ring to use.
    last_avail: u16,
    /// The index of the next entry of the used ring to fill.
    used_idx: u16,
    /// Buffers have been used since the transport last looked.
    used_some: bool,
    /// The time at which the device acts on the queue, after a notification
    /// with a delay.
    pub(super) due: Option<u64>,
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
    pub(super) fn new(max: u32) -> Self {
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
        if read_u16(this, self.driver.wrapping_add(2))? == self.last_avail {
            return interp_ok(None);
        }
        let num = self.num;
        let slot = u64::from(u32::from(self.last_avail) % num);
        let head = read_u16(this, self.driver.wrapping_add(4 + 2 * slot))?;
        self.last_avail = self.last_avail.wrapping_add(1);
        let mut chain = Chain { head, readable: Vec::new(), writable: Vec::new() };
        let mut index = head;
        loop {
            if u32::from(index) >= num
                || (chain.readable.len() + chain.writable.len()) as u32 == num
            {
                throw_unsup_format!("virtio: malformed descriptor chain at {head}");
            }
            let raw = device_read(this, self.desc.wrapping_add(16 * u64::from(index)), 16)?;
            let desc = Desc {
                addr: u64::from_le_bytes(raw[0..8].try_into().unwrap()),
                len: u32::from_le_bytes(raw[8..12].try_into().unwrap()),
            };
            let flags = u16::from_le_bytes(raw[12..14].try_into().unwrap());
            if flags & DESC_F_INDIRECT != 0 {
                throw_unsup_format!("virtio: indirect descriptors are not modelled");
            }
            if flags & DESC_F_WRITE != 0 {
                chain.writable.push(desc);
            } else if chain.writable.is_empty() {
                chain.readable.push(desc);
            } else {
                throw_unsup_format!(
                    "virtio: a device-readable descriptor follows a writable one"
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
        device_write(this, self.device.wrapping_add(4 + 8 * slot), &elem)?;
        self.used_idx = self.used_idx.wrapping_add(1);
        device_write(this, self.device.wrapping_add(2), &self.used_idx.to_le_bytes())?;
        self.used_some = true;
        interp_ok(())
    }
}

/// The device-side state that every transport has: the device, the handshake
/// state the driver builds up, and the queues.
pub struct VirtioCore {
    /// Names the device in reports, as the transport does: `virtio-mmio at 0x..`.
    label: String,
    /// Ticks from a notification to the device acting on the queue.
    delay: u64,
    pub(super) status: u32,
    pub(super) driver_features: u64,
    pub(super) queues: Vec<Queue>,
    device: Box<dyn VirtioDevice>,
}

impl VirtioCore {
    pub fn new(label: String, delay: u64, device: Box<dyn VirtioDevice>) -> Self {
        let queues = device.queue_sizes().iter().map(|&max| Queue::new(max)).collect();
        VirtioCore { label, delay, status: 0, driver_features: 0, queues, device }
    }

    pub fn device(&self) -> &dyn VirtioDevice {
        &*self.device
    }

    /// The driver wrote 0 to the status: the device forgets everything.
    pub fn reset(&mut self) {
        self.status = 0;
        self.driver_features = 0;
        for queue in &mut self.queues {
            *queue = Queue::new(queue.max);
        }
        self.device.reset();
    }

    /// The driver wrote `value`, not 0, to the status. The driver must accept
    /// `VIRTIO_F_VERSION_1` and only offered features, or `FEATURES_OK` stays
    /// clear (section 3.1.1); a feature the device offers but KMiri does not
    /// model is reported when the driver accepts it.
    pub fn set_status<'tcx>(&mut self, mut value: u32) -> InterpResult<'tcx> {
        if value & STATUS_FEATURES_OK != 0 && self.status & STATUS_FEATURES_OK == 0 {
            let accepted = self.driver_features;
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
        if value & STATUS_DRIVER_OK != 0 && value & STATUS_FEATURES_OK == 0 {
            throw_unsup_format!("{}: DRIVER_OK set without FEATURES_OK", self.label);
        }
        self.status = value;
        interp_ok(())
    }

    /// The driver notified queue `index`. Returns whether the device used
    /// buffers now and wants to interrupt.
    pub fn notify<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        index: usize,
    ) -> InterpResult<'tcx, bool> {
        if self.delay == 0 {
            return self.act(this, index);
        }
        if let Some(queue) = self.queues.get_mut(index) {
            let due = this.machine.time_now().saturating_add(self.delay);
            queue.due.get_or_insert(due);
        }
        interp_ok(false)
    }

    /// The device uses the buffers available in queue `index`. Returns
    /// whether it used some and the driver wants to hear of it.
    fn act<'tcx>(&mut self, this: &mut MiriInterpCx<'tcx>, index: usize) -> InterpResult<'tcx, bool> {
        let driver_ok = self.status & STATUS_DRIVER_OK != 0;
        let Some(queue) = self.queues.get_mut(index) else {
            return interp_ok(false);
        };
        if !driver_ok || !queue.ready {
            return interp_ok(false);
        }
        self.device.notify(this, index, queue)?;
        interp_ok(
            std::mem::take(&mut queue.used_some)
                && read_u16(this, queue.driver)? & AVAIL_F_NO_INTERRUPT == 0,
        )
    }

    /// The time at which the device next acts by itself.
    pub fn next_event(&self) -> Option<u64> {
        self.queues.iter().filter_map(|queue| queue.due).min()
    }

    /// Lets the device act on the queues whose time has come, and returns
    /// the queues for which it wants to interrupt.
    pub fn advance<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        now: u64,
    ) -> InterpResult<'tcx, Vec<usize>> {
        let mut raised = Vec::new();
        for index in 0..self.queues.len() {
            if self.queues[index].due.is_some_and(|due| due <= now) {
                self.queues[index].due = None;
                if self.act(this, index)? {
                    raised.push(index);
                }
            }
        }
        interp_ok(raised)
    }
}

pub(super) fn read_u16<'tcx>(this: &mut MiriInterpCx<'tcx>, paddr: u64) -> InterpResult<'tcx, u16> {
    let bytes = device_read(this, paddr, 2)?;
    interp_ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}
