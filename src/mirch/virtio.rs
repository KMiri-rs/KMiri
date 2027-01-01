//! The parts of a virtio device that do not depend on how it is attached to
//! the machine: the split virtqueues (VIRTIO 1.3, section 2.7), the status
//! and feature handshake (section 3.1.1), and the way the device acts on the
//! buffers the driver makes available. The MMIO transport (`virtio_mmio.rs`)
//! puts them behind its registers.
//!
//! The handshake state, the queue setup and the queues are rust-vmm's
//! `virtio-device` (`VirtioConfig` and the `VirtioDevice` state machine) and
//! `virtio-queue`. What a driver does that they
//! ignore they only log; KMiri reports it (`rvmm_log.rs`). KMiri adds the
//! status as QEMU takes it (`VirtioCore::write_status`), when the device acts,
//! and what it does with the buffers (`VirtioDevice::notify`, with its DMA
//! through `guest.rs`).
//!
//! The device acts on buffers when the driver notifies their queue, `delay`
//! nanoseconds later (`DEFAULT_DELAY` if the config does not say). With a
//! `delay` of 0 the notification returns once the device has used every
//! buffer it can, as a device as fast as can be would. With a `delay` of `d`
//! it returns at once and the device uses the buffers `d` nanoseconds of the
//! machine's time (`clock.rs`) later, as a device that works on its own does:
//! whatever the driver has made available by then, on the CPU thread that is
//! active then. Further notifications before then change nothing. Every
//! access it makes to the rings and the buffers is a DMA access (`dma.rs`).
//! After using buffers the device sets the used-buffer bit of its interrupt
//! status, which makes its interrupt line active (`virtio_mmio.rs`), unless the driver asked for no interrupt: `VIRTQ_AVAIL_F_NO_INTERRUPT`
//! (section 2.7.10), which `virtio-queue` does not model, or, if it accepted
//! `VIRTIO_RING_F_EVENT_IDX`, the used event, which it does. With the event
//! index the device also writes the available event after taking buffers:
//! the index of the next buffer it will take, as QEMU's `virtqueue_split_pop`
//! does after each one, so that the driver notifies the queue again once it
//! makes that buffer available.
//!
//! A device may also act by itself, when input arrives for it
//! (`VirtioDevice::arrive`), and may notify the driver of a change of its
//! configuration space, as QEMU's `virtio_notify_config` does: with
//! `DRIVER_OK` set, the interrupt status gets both its bits (QEMU sets 3, not
//! the configuration-change bit alone) and the configuration generation goes
//! up. A reset keeps the generation, as on QEMU.

use std::borrow::{Borrow, BorrowMut};
use std::sync::atomic::Ordering;

use virtio_device::{VirtioConfig, VirtioDeviceActions, VirtioDeviceType, VirtioMmioDevice};
use virtio_queue::QueueT;
use vm_memory::{Bytes, GuestAddress};

use super::dma::device_read;
use super::guest::Guest;
use super::rvmm_log;
use crate::*;

/// The `delay` of a device whose config gives none, in nanoseconds. It is not
/// 0: a driver that does not wait for the device would never be caught by one
/// that is done at once.
pub const DEFAULT_DELAY: u64 = 1000;

pub fn default_delay() -> u64 {
    DEFAULT_DELAY
}

pub const F_INDIRECT_DESC: u64 = 1 << 28;
pub const F_EVENT_IDX: u64 = 1 << 29;
pub const F_VERSION_1: u64 = 1 << 32;
/// The device reaches memory as the platform has it for devices: through
/// address translation (`dma.rs`).
pub const F_ACCESS_PLATFORM: u64 = 1 << 33;
pub const F_RING_RESET: u64 = 1 << 40;
pub const STATUS_ACKNOWLEDGE: u8 = 1;
pub const STATUS_DRIVER: u8 = 2;
pub const STATUS_DRIVER_OK: u8 = 4;
pub const STATUS_FEATURES_OK: u8 = 8;
const AVAIL_F_NO_INTERRUPT: u16 = 1;
/// The used-buffer bit of the interrupt status.
const INTERRUPT_USED_BUFFER: u8 = 1;
/// The configuration-change bit of the interrupt status.
const INTERRUPT_CONFIG: u8 = 2;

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
    /// The driver reads `size` bytes at `offset` in the configuration space:
    /// the value, if the device gives it other than as `config_space` has it.
    fn config_read(&mut self, _offset: u64, _size: u64) -> Option<u64> {
        None
    }
    /// The driver wrote `data` at `offset` in the configuration space.
    /// Returns whether the device notifies the driver of a configuration
    /// change (QEMU's `virtio_notify_config`).
    fn write_config(&mut self, _offset: u64, _data: &[u8]) -> bool {
        false
    }
    /// Called when the driver resets the device.
    fn reset(&mut self) {}
    /// A queue the device has to look at by itself (input arrived for it),
    /// asked after each `notify`.
    fn pending_queue(&mut self) -> Option<usize> {
        None
    }
    /// The time (`clock.rs`) at which input next arrives for the device by
    /// itself, if it will.
    fn next_input(&self) -> Option<u64> {
        None
    }
    /// Input that is due by `now` arrives; `ready(q)`: whether the driver has
    /// set `DRIVER_OK` and queue `q` up. Asked whenever the device is brought
    /// up to the time. Returns the queue the device then acts on, at once.
    fn arrive(&mut self, _now: u64, _ready: &dyn Fn(usize) -> bool) -> Option<usize> {
        None
    }
    /// Uses the buffers the driver has made available in queue `index`.
    fn notify<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        index: usize,
        queue: &mut Queue,
    ) -> InterpResult<'tcx>;
}

/// A split virtqueue, as the device sees it while it acts: rust-vmm's
/// `virtio-queue` (`ring`), with the setup `virtio-device` keeps, read and
/// filled through guest memory that `guest.rs` gives it.
pub struct Queue {
    ring: virtio_queue::Queue,
    /// Buffers have been used since the transport last looked.
    used_some: bool,
    /// The driver accepted `VIRTIO_F_INDIRECT_DESC`.
    pub indirect: bool,
    /// The features the driver accepted.
    pub driver_features: u64,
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
    fn new(ring: virtio_queue::Queue, driver_features: u64) -> Self {
        let indirect = driver_features & F_INDIRECT_DESC != 0;
        Queue { ring, used_some: false, indirect, driver_features }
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
        let guest = Guest::new(this);
        let result = f(&mut self.ring, &guest);
        guest.finish()?;
        match result {
            Ok(used) => self.used_some |= used,
            Err(error) => throw_unsup_format!("{label}: {error}"),
        }
        interp_ok(())
    }

    /// Whether the driver has made a descriptor chain available that the
    /// device has not taken yet: QEMU's `virtio_queue_empty`, negated.
    pub fn has_available<'tcx>(&self, this: &mut MiriInterpCx<'tcx>) -> InterpResult<'tcx, bool> {
        let guest = Guest::new(this);
        let avail = self.ring.avail_idx(&guest, Ordering::Acquire);
        guest.finish()?;
        match avail {
            Ok(avail) => interp_ok(avail.0 != self.ring.next_avail()),
            Err(error) => throw_unsup_format!("virtio: the available index: {error}"),
        }
    }

    /// How many descriptor chains the driver has made available that the
    /// device has not taken yet.
    pub fn available<'tcx>(&self, this: &mut MiriInterpCx<'tcx>) -> InterpResult<'tcx, u16> {
        let guest = Guest::new(this);
        let avail = self.ring.avail_idx(&guest, Ordering::Acquire);
        guest.finish()?;
        match avail {
            Ok(avail) => interp_ok(avail.0.wrapping_sub(self.ring.next_avail())),
            Err(error) => throw_unsup_format!("virtio: the available index: {error}"),
        }
    }

    /// The next available descriptor chain, if any.
    pub fn pop<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
    ) -> InterpResult<'tcx, Option<Chain>> {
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

/// What `virtio-device` keeps of a device (`VirtioConfig`), which gives it
/// the `VirtioDevice` state machine and the MMIO register layout, and the
/// notifications the MMIO layout passed on.
pub struct Registers {
    pub config: VirtioConfig<virtio_queue::Queue>,
    device_id: u32,
    /// The queues the driver notified during the last MMIO register write.
    pub notified: Vec<u16>,
    /// The fresh state a reset returns to: the features, each queue's size
    /// and maximum size, the configuration space.
    initial: (u64, Vec<(u32, u32)>, Vec<u8>),
}

impl Registers {
    fn new(device: &dyn VirtioDevice, features: u64, queue_max: u32) -> Self {
        let sizes = device.queue_sizes().iter().map(|&size| (size, queue_max)).collect();
        let initial = (features, sizes, device.config_space());
        Registers { config: Self::fresh(&initial), device_id: device.device_id(), notified: Vec::new(), initial }
    }

    /// The fresh state: each queue with its size and the largest size the
    /// driver may give it.
    fn fresh(
        (features, sizes, space): &(u64, Vec<(u32, u32)>, Vec<u8>),
    ) -> VirtioConfig<virtio_queue::Queue> {
        let queues = sizes
            .iter()
            .map(|&(size, max)| {
                let mut queue = virtio_queue::Queue::new(max as u16)
                    .expect("the maximum size of a virtqueue is a power of 2 up to 32768");
                queue.set_size(size as u16);
                queue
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

    /// The driver wrote 0 to the status: everything starts over, but for
    /// the configuration generation, which QEMU's `virtio_reset` keeps.
    fn reset(&mut self) -> Result<(), ()> {
        let generation = self.config.config_generation;
        self.config = Self::fresh(&self.initial);
        self.config.config_generation = generation;
        Ok(())
    }
}

impl VirtioMmioDevice for Registers {
    fn queue_notify(&mut self, val: u32) {
        self.notified.push(val as u16);
    }
}

/// The device-side state that every transport has: the registers
/// `virtio-device` keeps, the device, and when it acts.
pub struct VirtioCore {
    /// Names the device in reports, as the transport does: `virtio-mmio at 0x..`.
    pub label: String,
    /// Nanoseconds from a notification to the device acting on the queue.
    delay: u64,
    pub registers: Registers,
    device: Box<dyn VirtioDevice>,
    /// The features that the machine adds to those of the device, which the
    /// driver has to accept: `F_ACCESS_PLATFORM` with address translation.
    required_features: u64,
    /// For each queue, when the device acts on it after a notification.
    due: Vec<Option<u64>>,
}

impl VirtioCore {
    /// `queue_max`: the largest size the driver may give a queue.
    /// `translation`: the machine translates the device's accesses to memory.
    pub fn new(
        label: String,
        delay: u64,
        device: Box<dyn VirtioDevice>,
        queue_max: u32,
        translation: bool,
    ) -> Self {
        rvmm_log::install();
        let required_features = if translation { F_ACCESS_PLATFORM } else { 0 };
        let registers =
            Registers::new(&*device, device.features() | required_features, queue_max);
        let due = vec![None; registers.config.queues.len()];
        VirtioCore { label, delay, registers, device, required_features, due }
    }

    pub fn status(&self) -> u8 {
        self.registers.config.device_status
    }

    /// The driver reads `size` bytes at `offset` in the configuration space:
    /// the value, if the device gives it other than as the space has it.
    pub fn config_read(&mut self, offset: u64, size: u64) -> Option<u64> {
        self.device.config_read(offset, size)
    }

    /// The driver wrote `data` at `offset` in the configuration space: the
    /// device acts on it, and the space reads as the device has it then.
    pub fn write_config(&mut self, offset: u64, data: &[u8]) {
        let notify = self.device.write_config(offset, data);
        self.registers.config.config_space = self.device.config_space();
        // QEMU's `virtio_notify_config`.
        if notify && self.status() & STATUS_DRIVER_OK != 0 {
            let config = &mut self.registers.config;
            config
                .interrupt_status
                .fetch_or(INTERRUPT_USED_BUFFER | INTERRUPT_CONFIG, Ordering::SeqCst);
            config.config_generation = config.config_generation.wrapping_add(1);
        }
    }

    pub fn interrupt_status(&self) -> u8 {
        self.registers.config.interrupt_status.load(Ordering::SeqCst)
    }

    /// Reports what the libraries ignored since the last check.
    pub fn check<'tcx>(&self) -> InterpResult<'tcx> {
        rvmm_log::check(&self.label)
    }

    /// The driver wrote `value`, not 0, to the status; `apply` hands one
    /// status to `virtio-device` through the transport's register.
    ///
    /// - The driver must accept only offered features, or `FEATURES_OK` stays
    ///   clear (section 3.1.1); `virtio-device` would only log unoffered
    ///   features. With address translation it must accept
    ///   `VIRTIO_F_ACCESS_PLATFORM`, as on QEMU (`virtio_validate_features`).
    ///   A driver that does not accept `VIRTIO_F_VERSION_1` is
    ///   taken: the specification lets a device refuse it (section 6.2), but
    ///   QEMU's virtio-pci devices do not, modern-only ones included (QEMU
    ///   10.2 with DragonOS's block driver, which does not accept it). A
    ///   feature the device offers as on QEMU but KMiri does not model is
    ///   reported when the driver accepts it.
    /// - QEMU takes a status that sets several bits at once (Asterinas's test
    ///   drivers write `ACKNOWLEDGE | DRIVER`); `virtio-device` takes one step
    ///   at a time. The bits the driver adds are handed to it one by one, in
    ///   the order of section 3.1.1.
    pub fn write_status<'tcx>(
        &mut self,
        mut value: u8,
        mut apply: impl FnMut(&mut Registers, u8),
    ) -> InterpResult<'tcx> {
        let old = self.status();
        if value & STATUS_FEATURES_OK != 0 && old & STATUS_FEATURES_OK == 0 {
            let accepted = self.registers.config.driver_features;
            let required = self.required_features;
            let unmodelled = accepted & !(self.device.modelled_features() | required);
            if accepted & !(self.device.features() | required) != 0 || accepted & required != required
            {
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
            apply(&mut self.registers, step);
            self.check()?;
        }
        interp_ok(())
    }

    /// The driver reset the device through `virtio-device`: the device and
    /// its pending work go too, and the space reads as the device has it then.
    pub fn reset(&mut self) {
        self.device.reset();
        self.due.fill(None);
        self.registers.config.config_space = self.device.config_space();
    }

    /// The driver notified queue `index`.
    pub fn notify<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        index: usize,
    ) -> InterpResult<'tcx> {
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
        let config = &mut self.registers.config;
        let driver_ok = config.device_status & STATUS_DRIVER_OK != 0;
        let event_idx = config.driver_features & F_EVENT_IDX != 0;
        let driver_features = config.driver_features;
        let Some(slot) = config.queues.get_mut(index) else {
            return interp_ok(());
        };
        if !driver_ok || !slot.ready() {
            return interp_ok(());
        }
        let max = slot.max_size();
        let mut ring = std::mem::replace(slot, virtio_queue::Queue::new(max).unwrap());
        ring.set_event_idx(event_idx);
        let next_avail = ring.next_avail();
        let mut queue = Queue::new(ring, driver_features);
        let result = self.device.notify(this, index, &mut queue).report_err();
        // Acting may change the configuration space (virtio-net: the MAC
        // address); it reads as the device has it then.
        self.registers.config.config_space = self.device.config_space();
        if let Some(pending) = self.device.pending_queue()
            && let Some(due) = self.due.get_mut(pending)
        {
            due.get_or_insert(this.machine.time_now());
        }
        let used = queue.used_some;
        let mut ring = queue.ring;
        if let Err(error) = result {
            self.registers.config.queues[index] = ring;
            return Err(error).into();
        }
        if event_idx && ring.next_avail() != next_avail {
            // `avail_event` becomes the index of the next buffer to take.
            let guest = Guest::new(this);
            let written = ring.enable_notification(&guest);
            guest.finish()?;
            if let Err(error) = written {
                throw_unsup_format!("{}: the available event: {error}", self.label);
            }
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
            let status = &self.registers.config.interrupt_status;
            status.fetch_or(INTERRUPT_USED_BUFFER, Ordering::SeqCst);
        }
        interp_ok(())
    }

    /// The time at which the device next acts by itself.
    pub fn next_event(&self) -> Option<u64> {
        self.due.iter().flatten().copied().chain(self.device.next_input()).min()
    }

    /// Lets the device act on the queues whose time has come.
    pub fn advance<'tcx>(&mut self, this: &mut MiriInterpCx<'tcx>, now: u64) -> InterpResult<'tcx> {
        let driver_ok = self.status() & STATUS_DRIVER_OK != 0;
        let queues = &self.registers.config.queues;
        let ready =
            |index: usize| driver_ok && queues.get(index).is_some_and(|queue| queue.ready());
        if let Some(index) = self.device.arrive(now, &ready)
            && let Some(due) = self.due.get_mut(index)
        {
            due.get_or_insert(now);
        }
        for index in 0..self.due.len() {
            if self.due[index].is_some_and(|due| due <= now) {
                self.due[index] = None;
                self.act(this, index)?;
            }
        }
        interp_ok(())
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
