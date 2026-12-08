//! The virtio PCI transport, the modern one (VIRTIO 1.3, section 4.1), as
//! QEMU's `virtio-*-pci` devices with `disable-legacy=on` have it
//! (`hw/virtio/virtio-pci.c`), for the devices in `virtio_blk.rs` and
//! `virtio_rng.rs`. The queues, the handshake and what the device does with
//! the buffers are in `virtio.rs`.
//!
//! The function has the IDs QEMU gives it (vendor 0x1af4, device 0x1040 plus
//! the virtio device ID, subsystem vendor 0x1af4 and subsystem 0x1100,
//! revision 1, interrupt pin INTA) and the vendor-specific capabilities of
//! QEMU's layout, which the driver finds by walking the list: the common
//! configuration, the ISR status, the device-specific configuration, the
//! notification area (with a multiplier of 4) and the PCI configuration access
//! capability, in the order QEMU adds them, so that the list is in reverse
//! order and the capabilities are at 0x40, 0x50, 0x60, 0x70 and 0x84. All
//! the regions are in BAR 4, a 16 KiB 64-bit prefetchable BAR, 4 KiB each at
//! 0x0 (common), 0x1000 (ISR), 0x2000 (device-specific) and 0x3000
//! (notification).
//!
//! The common configuration registers are decoded by their offset, as QEMU
//! does: the size of the access is not looked at, and a register that does
//! not exist reads 0. The registers behave as in QEMU's `virtio_pci_common_read`
//! and `virtio_pci_common_write`:
//!
//! - `num_queues` is the number of the highest queue with a size, plus one.
//! - The size, the three addresses and the MSI-X vector of the selected queue
//!   are kept apart from the queue until the driver writes 1 to `queue_enable`;
//!   any other value is an error that QEMU reports with `virtio_error`, which
//!   KMiri reports as unsupported.
//! - A queue size must be a power of two and at most the device's maximum; QEMU
//!   takes any size up to 1024, and KMiri reports the others as unsupported.
//! - A write of 0 to the status resets the device.
//! - Reading the ISR status returns it and clears it.
//!
//! After the device uses buffers the transport sets the queue interrupt bit
//! of the ISR status, and with MSI-X enabled raises the vector the driver set
//! for the queue (`queue_msix_vector`) if it set one, as QEMU's
//! `virtio_pci_notify` does. The device has `vectors` vectors (2 by default,
//! for the configuration and for its queue) in the table of BAR 1
//! (`msix.rs`); a driver may write `NO_VECTOR` (0xffff) or a number that is
//! not one of them, which QEMU turns into `NO_VECTOR`, and then gets no
//! interrupt for the queue. Without MSI-X a driver would see INTx, which is not
//! modelled: nothing is delivered then.
//!
//! Not modelled: the legacy interface, an access that is not aligned to its size, the PCI configuration access
//! capability's window (a write to the bytes of it is reported), the queue
//! reset and the notification data registers, notifications with the wrong
//! offsets for queues that do not exist, and the writes of the driver to the
//! device-specific configuration. The device may use DMA only while the
//! function's bus master bit is set; the transport reports it otherwise.

use super::msix::{Msi, Msix};
use super::pci::{BarKind, BarSpec, PciCapability, PciFunction, PciIds};
use serde::Deserialize;

use super::virtio::{Queue, VirtioCore, VirtioDevice};
use crate::*;

const BAR_MSIX: u8 = 1;
const BAR_MSIX_SIZE: u64 = 0x1000;
const BAR_VIRTIO: u8 = 4;
const BAR_VIRTIO_SIZE: u64 = 0x4000;
const REGION_SIZE: u64 = 0x1000;
const COMMON_OFFSET: u64 = 0x0;
const ISR_OFFSET: u64 = 0x1000;
const DEVICE_OFFSET: u64 = 0x2000;
const NOTIFY_OFFSET: u64 = 0x3000;
/// QEMU's `notify_off_multiplier`, with `VIRTIO_PCI_QUEUE_ADDR_SHIFT`.
const NOTIFY_MULTIPLIER: u32 = 4;

const CAP_COMMON: u8 = 1;
const CAP_NOTIFY: u8 = 2;
const CAP_ISR: u8 = 3;
const CAP_DEVICE: u8 = 4;
const CAP_PCI: u8 = 5;

const ISR_QUEUE: u8 = 1;
/// The value of a vector register that means no vector.
const NO_VECTOR: u16 = 0xffff;

/// The class code of a virtio entropy source (PCI "other"), and of a block
/// device (SCSI storage), as QEMU sets them.
pub const PCI_CLASS_OTHERS: u32 = 0x00_ff_00;
pub const PCI_CLASS_SCSI: u32 = 0x01_00_00;

/// `[[virtio_rng_pci]]` in the KMiri config: an entropy device (`virtio_rng.rs`)
/// in slot `slot` (1 to 31) of bus 0.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VirtioRngPciConfigToml {
    pub slot: u8,
    /// The number of MSI-X vectors (QEMU's `vectors` property).
    #[serde(default = "default_vectors")]
    pub vectors: usize,
}

/// `[[virtio_blk_pci]]` in the KMiri config: a block device (`virtio_blk.rs`)
/// of `capacity_sectors` sectors in slot `slot` of bus 0.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VirtioBlkPciConfigToml {
    pub slot: u8,
    pub capacity_sectors: u64,
    /// Ticks from a notification to the completion of the requests, as for
    /// `[virtio_blk]`.
    #[serde(default)]
    pub delay: u64,
    /// The number of MSI-X vectors (QEMU's `vectors` property).
    #[serde(default = "default_vectors")]
    pub vectors: usize,
}

/// QEMU's default: one vector for the configuration, one for each of the
/// device's queues (the two devices have one queue).
fn default_vectors() -> usize {
    2
}

/// The most vectors the table fits: it must end before the pending bit array.
pub const MAX_VECTORS: usize = 128;

/// What the driver has written for a queue and has not yet enabled.
#[derive(Clone, Default)]
struct Staged {
    size: u32,
    desc: u64,
    driver: u64,
    device: u64,
}

pub struct VirtioPci {
    class: u32,
    core: VirtioCore,
    device_features_sel: u32,
    driver_features_sel: u32,
    queue_sel: u16,
    staged: Vec<Staged>,
    isr: u8,
    msix: Msix,
    config_vector: u16,
    queue_vectors: Vec<u16>,
}

impl VirtioPci {
    pub fn new(class: u32, delay: u64, vectors: usize, device: Box<dyn VirtioDevice>) -> Self {
        let core = VirtioCore::new("virtio-pci".to_string(), delay, device);
        let staged = Self::fresh(&core);
        let queue_vectors = vec![NO_VECTOR; staged.len()];
        VirtioPci {
            class,
            core,
            device_features_sel: 0,
            driver_features_sel: 0,
            queue_sel: 0,
            staged,
            isr: 0,
            msix: Msix::new(BAR_MSIX, vectors),
            config_vector: NO_VECTOR,
            queue_vectors,
        }
    }

    fn fresh(core: &VirtioCore) -> Vec<Staged> {
        core.queues.iter().map(|queue| Staged { size: queue.max, ..Staged::default() }).collect()
    }

    fn reset(&mut self) {
        self.core.reset();
        self.staged = Self::fresh(&self.core);
        self.device_features_sel = 0;
        self.driver_features_sel = 0;
        self.queue_sel = 0;
        self.isr = 0;
        self.config_vector = NO_VECTOR;
        self.queue_vectors.fill(NO_VECTOR);
        self.msix.reset();
    }

    /// The device used buffers of queue `queue` and wants to interrupt: the
    /// ISR status gets its bit, and with MSI-X enabled the queue's vector,
    /// if it has one, is raised.
    fn interrupt<'tcx>(&mut self, queue: usize, bus_master: bool) -> InterpResult<'tcx> {
        self.isr |= ISR_QUEUE;
        let vector = self.queue_vectors[queue];
        if self.msix.enabled() && vector != NO_VECTOR {
            self.msix.notify(usize::from(vector), bus_master)?;
        }
        interp_ok(())
    }

    fn selected(&self) -> Option<(&Queue, &Staged)> {
        let index = usize::from(self.queue_sel);
        self.core.queues.get(index).zip(self.staged.get(index))
    }

    fn common_read(&self, offset: u64) -> u64 {
        let features = self.core.device().features();
        let sized = self.core.queues.iter().rposition(|queue| queue.max != 0);
        match offset {
            0x00 => u64::from(self.device_features_sel),
            0x04 => match self.device_features_sel {
                0 => features & 0xffff_ffff,
                1 => features >> 32,
                _ => 0,
            },
            0x08 => u64::from(self.driver_features_sel),
            0x0c => match self.driver_features_sel {
                0 => self.core.driver_features & 0xffff_ffff,
                1 => self.core.driver_features >> 32,
                _ => 0,
            },
            0x10 => u64::from(self.config_vector),
            0x12 => sized.map_or(0, |last| last as u64 + 1),
            0x14 => u64::from(self.core.status),
            // The configuration never changes.
            0x15 => 0,
            0x16 => u64::from(self.queue_sel),
            0x18 => self.selected().map_or(0, |(_, staged)| u64::from(staged.size)),
            0x1a => self.queue_vectors.get(usize::from(self.queue_sel)).map_or(u64::from(NO_VECTOR), |&vector| u64::from(vector)),
            0x1c => self.selected().map_or(0, |(queue, _)| u64::from(queue.ready)),
            0x1e => u64::from(self.queue_sel),
            0x20 => self.selected().map_or(0, |(_, s)| s.desc & 0xffff_ffff),
            0x24 => self.selected().map_or(0, |(_, s)| s.desc >> 32),
            0x28 => self.selected().map_or(0, |(_, s)| s.driver & 0xffff_ffff),
            0x2c => self.selected().map_or(0, |(_, s)| s.driver >> 32),
            0x30 => self.selected().map_or(0, |(_, s)| s.device & 0xffff_ffff),
            0x34 => self.selected().map_or(0, |(_, s)| s.device >> 32),
            _ => 0,
        }
    }

    fn common_write<'tcx>(&mut self, offset: u64, value: u64) -> InterpResult<'tcx> {
        let low = |field: &mut u64| *field = *field & !0xffff_ffff | (value & 0xffff_ffff);
        let high = |field: &mut u64| *field = *field & 0xffff_ffff | (value & 0xffff_ffff) << 32;
        let index = usize::from(self.queue_sel);
        match offset {
            0x00 => self.device_features_sel = value as u32,
            0x08 => self.driver_features_sel = value as u32,
            // As QEMU's `virtio_set_features`, ignore a write after FEATURES_OK.
            0x0c if self.core.status & 8 == 0 => match self.driver_features_sel {
                0 => self.core.driver_features = self.core.driver_features & !0xffff_ffff | (value & 0xffff_ffff),
                1 => self.core.driver_features = self.core.driver_features & 0xffff_ffff | (value & 0xffff_ffff) << 32,
                _ => {}
            },
            // A vector that the function does not have becomes `NO_VECTOR`.
            0x10 | 0x1a => {
                let vector = match value as u16 {
                    vector if usize::from(vector) < self.msix.vectors() => vector,
                    _ => NO_VECTOR,
                };
                if offset == 0x10 {
                    self.config_vector = vector;
                } else if let Some(slot) = self.queue_vectors.get_mut(index) {
                    *slot = vector;
                }
            }
            0x14 =>
                if value & 0xff == 0 {
                    self.reset();
                } else {
                    self.core.set_status(value as u32 & 0xff)?;
                },
            0x16 => self.queue_sel = value as u16,
            0x18 =>
                if let Some((queue, _)) = self.selected() {
                    let value = value as u32 & 0xffff;
                    if value == 0 || value > queue.max || !value.is_power_of_two() {
                        throw_unsup_format!(
                            "virtio-pci: queue size {value} (at most {})",
                            queue.max
                        );
                    }
                    self.staged[index].size = value;
                },
            0x1c =>
                if index < self.core.queues.len() {
                    if value as u16 != 1 {
                        throw_unsup_format!(
                            "virtio-pci: a write of {:#x} to queue_enable; QEMU reports it as a device error",
                            value as u16
                        );
                    }
                    let staged = self.staged[index].clone();
                    let queue = &mut self.core.queues[index];
                    queue.num = staged.size;
                    queue.desc = staged.desc;
                    queue.driver = staged.driver;
                    queue.device = staged.device;
                    queue.ready = true;
                },
            0x20 | 0x24 | 0x28 | 0x2c | 0x30 | 0x34 =>
                if let Some(staged) = self.staged.get_mut(index) {
                    let field = match offset & !4 {
                        0x20 => &mut staged.desc,
                        0x28 => &mut staged.driver,
                        _ => &mut staged.device,
                    };
                    if offset & 4 == 0 { low(field) } else { high(field) }
                },
            0x3a =>
                if value as u16 == 1 && index < self.core.queues.len() {
                    throw_unsup_format!("virtio-pci: a queue reset, which KMiri does not model");
                },
            // The read-only registers, and the ones QEMU ignores.
            _ => {}
        }
        interp_ok(())
    }

    /// One access of up to 4 bytes.
    fn access_small<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        bus_master: bool,
        offset: u64,
        size: u64,
        value: Option<u64>,
    ) -> InterpResult<'tcx, u64> {
        // The memory API of QEMU cuts the value of an access to its size.
        let mask = u64::MAX >> (64 - 8 * size);
        let value = value.map(|value| value & mask);
        if offset / REGION_SIZE != (offset + size - 1) / REGION_SIZE {
            throw_unsup_format!(
                "virtio-pci: a {size}-byte access at offset {offset:#x} of BAR 4 crosses the edge of a region"
            );
        }
        let within = offset % REGION_SIZE;
        let result = match (offset & !(REGION_SIZE - 1), value) {
            (COMMON_OFFSET, None) => interp_ok(self.common_read(within)),
            (COMMON_OFFSET, Some(value)) => {
                self.common_write(within, value)?;
                interp_ok(0)
            }
            (ISR_OFFSET, None) => interp_ok(u64::from(std::mem::take(&mut self.isr))),
            (DEVICE_OFFSET, None) => interp_ok(self.core.device().read_config(within, size)),
            (NOTIFY_OFFSET, None) => interp_ok(0),
            (NOTIFY_OFFSET, Some(_)) => {
                let queue = (within / u64::from(NOTIFY_MULTIPLIER)) as usize;
                if queue < self.core.queues.len() && self.core.status & 4 != 0 && !bus_master {
                    throw_unsup_format!(
                        "virtio-pci: the device would use DMA with the bus master bit of its command register clear, which KMiri does not model"
                    );
                }
                if self.core.notify(this, queue)? {
                    self.interrupt(queue, bus_master)?;
                }
                interp_ok(0)
            }
            // Writes to the ISR status and the device-specific configuration.
            _ => interp_ok(0),
        };
        result.map(|value| value & mask)
    }
}

/// A `virtio_pci_cap` structure (section 4.1.4): `cap_len` bytes with the
/// vendor-specific capability ID 9, the type, the BAR and the region.
fn virtio_cap(cfg_type: u8, offset: u64, length: u64, extra: &[u8]) -> PciCapability {
    let cap_len = 16 + extra.len();
    let mut bytes = vec![0u8; cap_len];
    bytes[0] = 0x09;
    bytes[2] = cap_len as u8;
    bytes[3] = cfg_type;
    bytes[4] = BAR_VIRTIO;
    bytes[8..12].copy_from_slice(&(offset as u32).to_le_bytes());
    bytes[12..16].copy_from_slice(&(length as u32).to_le_bytes());
    bytes[16..].copy_from_slice(extra);
    // QEMU makes the BAR, offset and length of the PCI configuration access
    // capability writable; they are not modelled.
    let unmodelled = if cfg_type == CAP_PCI { 4..cap_len } else { 0..0 };
    PciCapability { writable: vec![0; cap_len], bytes, unmodelled }
}

impl PciFunction for VirtioPci {
    fn ids(&self) -> PciIds {
        PciIds {
            vendor: 0x1af4,
            device: 0x1040 + self.core.device().device_id() as u16,
            revision: 1,
            class: self.class,
            subsystem_vendor: 0x1af4,
            subsystem: 0x1100,
            interrupt_pin: 1,
        }
    }

    fn bars(&self) -> Vec<BarSpec> {
        vec![
            BarSpec { index: BAR_MSIX, size: BAR_MSIX_SIZE, kind: BarKind::Mem32 },
            BarSpec { index: BAR_VIRTIO, size: BAR_VIRTIO_SIZE, kind: BarKind::Mem64Prefetchable },
        ]
    }

    fn capabilities(&self) -> Vec<PciCapability> {
        vec![
            virtio_cap(CAP_COMMON, COMMON_OFFSET, REGION_SIZE, &[]),
            virtio_cap(CAP_ISR, ISR_OFFSET, REGION_SIZE, &[]),
            virtio_cap(CAP_DEVICE, DEVICE_OFFSET, REGION_SIZE, &[]),
            virtio_cap(CAP_NOTIFY, NOTIFY_OFFSET, REGION_SIZE, &NOTIFY_MULTIPLIER.to_le_bytes()),
            virtio_cap(CAP_PCI, 0, 0, &[0; 4]),
            self.msix.capability(),
        ]
    }

    fn bar_access<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        bus_master: bool,
        bar: u8,
        offset: u64,
        size: u64,
        value: Option<u64>,
    ) -> InterpResult<'tcx, u64> {
        if bar == BAR_MSIX {
            return self.msix.bar_access(bus_master, offset, size, value);
        }
        assert_eq!(bar, BAR_VIRTIO);
        // QEMU's regions do not accept a misaligned access (`valid.unaligned`
        // is false), and the access fails on the bus; KMiri does not model that.
        if size.is_power_of_two() && offset % size != 0 {
            throw_unsup_format!("virtio-pci: a {size}-byte access at the unaligned offset {offset:#x} of BAR 4");
        }
        match size {
            1 | 2 | 4 => self.access_small(this, bus_master, offset, size, value),
            // As QEMU's memory API does for regions that take 4 bytes at most.
            8 => {
                let low = self.access_small(this, bus_master, offset, 4, value.map(|v| v & 0xffff_ffff))?;
                let high = self.access_small(this, bus_master, offset + 4, 4, value.map(|v| v >> 32))?;
                interp_ok(low | high << 32)
            }
            _ => throw_unsup_format!("virtio-pci: a {size}-byte access to BAR 4"),
        }
    }

    fn next_event(&self) -> Option<u64> {
        self.core.next_event()
    }

    fn advance<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        bus_master: bool,
        now: u64,
    ) -> InterpResult<'tcx> {
        if self.core.next_event().is_some_and(|due| due <= now) && !bus_master {
            throw_unsup_format!(
                "virtio-pci: the device would use DMA with the bus master bit of its command register clear, which KMiri does not model"
            );
        }
        for queue in self.core.advance(this, now)? {
            self.interrupt(queue, bus_master)?;
        }
        interp_ok(())
    }

    fn config_written<'tcx>(&mut self, config: &[u8], bus_master: bool) -> InterpResult<'tcx> {
        self.msix.config_written(config, bus_master)
    }

    fn take_msis(&mut self) -> Vec<Msi> {
        self.msix.take()
    }
}
