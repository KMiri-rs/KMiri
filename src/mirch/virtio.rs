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

use virtio_queue::QueueT;
use vm_memory::{Bytes, GuestAddress};

use super::dma::device_read;
use super::guest::Guest;
use crate::*;

pub const F_INDIRECT_DESC: u64 = 1 << 28;
pub const F_EVENT_IDX: u64 = 1 << 29;
pub const F_VERSION_1: u64 = 1 << 32;
pub const F_RING_RESET: u64 = 1 << 40;
const STATUS_DRIVER_OK: u32 = 4;
const STATUS_FEATURES_OK: u32 = 8;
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
    /// The configuration space as bytes, up to the end of the MMIO window.
    fn config_space(&self) -> Vec<u8> {
        (0..0x100).map(|offset| self.read_config(offset, 1) as u8).collect()
    }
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

/// A split virtqueue. Its rings are read and filled by rust-vmm's
/// `virtio-queue` (`ring`) through guest memory that `guest.rs` gives it; the
/// transport sets the size, addresses and readiness in the other fields, which
/// are handed to `ring` before each use.
pub struct Queue {
    pub(super) max: u32,
    pub(super) num: u32,
    pub(super) ready: bool,
    pub(super) desc: u64,
    pub(super) driver: u64,
    pub(super) device: u64,
    ring: virtio_queue::Queue,
    /// Buffers have been used since the transport last looked.
    used_some: bool,
    /// The time at which the device acts on the queue, after a notification
    /// with a delay.
    pub(super) due: Option<u64>,
    /// The driver accepted `VIRTIO_F_INDIRECT_DESC`; the transport sets it
    /// before the device acts.
    pub indirect: bool,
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
            ring: virtio_queue::Queue::new(max.max(1) as u16)
                .expect("the maximum size of a virtqueue is a power of 2 up to 32768"),
            used_some: false,
            due: None,
            indirect: false,
        }
    }

    /// A queue whose setup `virtio-device` keeps in `ring` (`virtio_mmio.rs`).
    pub(super) fn from_ring(ring: virtio_queue::Queue) -> Self {
        Queue {
            max: ring.max_size().into(),
            num: ring.size().into(),
            ready: ring.ready(),
            desc: ring.desc_table(),
            driver: ring.avail_ring(),
            device: ring.used_ring(),
            ring,
            used_some: false,
            due: None,
            indirect: false,
        }
    }

    pub(super) fn into_ring(self) -> virtio_queue::Queue {
        self.ring
    }

    /// Whether buffers were used since the last call.
    pub(super) fn take_used(&mut self) -> bool {
        std::mem::take(&mut self.used_some)
    }

    /// Lets a device library use the ring itself, through guest memory
    /// (`guest.rs`): `f` returns whether it used buffers, or what it found
    /// wrong. A DMA error comes first.
    pub fn with_ring<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        label: &str,
        f: impl FnOnce(&mut virtio_queue::Queue, &Guest<'_, 'tcx>) -> Result<bool, String>,
    ) -> InterpResult<'tcx> {
        self.sync()?;
        let guest = Guest::new(this);
        let result = f(&mut self.ring, &guest);
        guest.finish()?;
        match result {
            Ok(used) => self.used_some |= used,
            Err(error) => throw_unsup_format!("{label}: {error}"),
        }
        interp_ok(())
    }

    /// Hands what the transport set to `ring`.
    fn sync<'tcx>(&mut self) -> InterpResult<'tcx> {
        let ring = &mut self.ring;
        ring.set_ready(self.ready);
        let set = ring
            .try_set_size(self.num as u16)
            .and_then(|()| ring.try_set_desc_table_address(GuestAddress(self.desc)))
            .and_then(|()| ring.try_set_avail_ring_address(GuestAddress(self.driver)))
            .and_then(|()| ring.try_set_used_ring_address(GuestAddress(self.device)));
        if let Err(error) = set {
            throw_unsup_format!("virtio: a queue the driver set up so: {error}");
        }
        interp_ok(())
    }

    /// The next available descriptor chain, if any.
    pub fn pop<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
    ) -> InterpResult<'tcx, Option<Chain>> {
        self.sync()?;
        let guest = Guest::new(this);
        let mut malformed = None;
        let chain = self.ring.pop_descriptor_chain(&guest).map(|descs| {
            let head = descs.head_index();
            if !self.indirect && uses_indirect(&self.ring, &guest, head) {
                malformed = Some(NOT_ACCEPTED_INDIRECT);
            }
            let mut chain = Chain { head, readable: Vec::new(), writable: Vec::new() };
            // `virtio-queue` ends a chain early, without saying so, where it
            // is malformed: an empty chain, or one whose last descriptor has
            // a next one, was cut short.
            let mut cut = true;
            for d in descs {
                cut = d.has_next();
                let desc = Desc { addr: d.addr().0, len: d.len() };
                if d.is_write_only() {
                    chain.writable.push(desc);
                } else if chain.writable.is_empty() {
                    chain.readable.push(desc);
                } else {
                    malformed.get_or_insert("a device-readable descriptor follows a writable one");
                    cut = false;
                    break;
                }
            }
            if cut {
                malformed.get_or_insert("malformed descriptor chain");
            }
            chain
        });
        guest.finish()?;
        if let (Some(what), Some(chain)) = (malformed, &chain) {
            throw_unsup_format!("virtio: {what} at {}", chain.head);
        }
        interp_ok(chain)
    }

    /// Returns the chain starting at `head` to the driver, with `written`
    /// bytes written to its device-writable buffers.
    pub fn push<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        head: u16,
        written: u32,
    ) -> InterpResult<'tcx> {
        self.sync()?;
        let guest = Guest::new(this);
        let result = self.ring.add_used(&guest, head, written);
        guest.finish()?;
        if let Err(error) = result {
            throw_unsup_format!("virtio: returning the chain at {head}: {error}");
        }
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
        queue.indirect = self.driver_features & F_INDIRECT_DESC != 0;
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

pub const NOT_ACCEPTED_INDIRECT: &str =
    "an indirect descriptor, but the driver did not accept VIRTIO_F_INDIRECT_DESC";

/// Whether the chain at `head` goes on in an indirect table. `virtio-queue`
/// follows one whether or not the driver accepted `VIRTIO_F_INDIRECT_DESC`,
/// so a device asks this when the driver did not (VIRTIO 1.3, 2.7.5.3.1: the
/// driver must not then set `VIRTQ_DESC_F_INDIRECT`).
pub fn uses_indirect(ring: &virtio_queue::Queue, guest: &Guest<'_, '_>, head: u16) -> bool {
    let mut index = head;
    for _ in 0..ring.size() {
        let at = ring.desc_table() + 16 * u64::from(index);
        let Ok(desc) = guest.read_obj::<virtio_queue::desc::split::Descriptor>(GuestAddress(at))
        else {
            return false;
        };
        if desc.refers_to_indirect_table() {
            return true;
        }
        if !desc.has_next() || desc.next() >= ring.size() {
            return false;
        }
        index = desc.next();
    }
    false
}

pub(super) fn read_u16<'tcx>(this: &mut MiriInterpCx<'tcx>, paddr: u64) -> InterpResult<'tcx, u16> {
    let bytes = device_read(this, paddr, 2)?;
    interp_ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}
