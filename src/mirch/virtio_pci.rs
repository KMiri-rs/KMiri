//! The virtio PCI transport, the modern one (VIRTIO 1.3, section 4.1), as
//! QEMU's `virtio-*-pci` devices with `disable-legacy=on` have it
//! (`hw/virtio/virtio-pci.c`), for the devices in `virtio_blk.rs` and
//! `virtio_rng.rs`. The queues, the handshake and what the device does with
//! the buffers are in `virtio.rs`: the state behind the common configuration
//! registers is rust-vmm's `virtio-device` (`VirtioConfig` and its
//! `VirtioDevice` state machine), as for the MMIO transport, and only the
//! register layout is here. `virtio-device` has no PCI layout.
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
//! not exist reads 0. Each register is the field of the same name that
//! `virtio-device` keeps, and a write goes through the same checks as the
//! MMIO register of the same field (`VirtioMmioDevice::write`): what they
//! ignore is reported (`rvmm_log.rs`). So:
//!
//! - The driver features are taken only while `DRIVER` is set and
//!   `FEATURES_OK` is not; QEMU ignores them after `FEATURES_OK`.
//! - The size and the three addresses of the selected queue are taken only
//!   after `FEATURES_OK` and before `DRIVER_OK`, and a queue size must be a
//!   power of two and at most the device's maximum (QEMU takes any size up to
//!   1024). The driver writes 1 to `queue_enable` to enable the queue; any
//!   other value is an error that QEMU reports with `virtio_error`, which KMiri
//!   reports as unsupported. Selecting a queue that does not exist and setting
//!   it up is reported.
//! - The status goes as on the MMIO transport (`VirtioCore::write_status`); a
//!   write of 0 resets the device.
//! - Reading the ISR status returns the interrupt status and clears it.
//!
//! After the device uses buffers the transport sets the queue interrupt bit
//! of the ISR status, and with MSI-X enabled raises the vector the driver set
//! for the queue (`queue_msix_vector`) if it set one, as QEMU's
//! `virtio_pci_notify` does. The device has `vectors` vectors (2 by default,
//! for the configuration and for its queue) in the table of BAR 1
//! (`msix.rs`); a driver may write `NO_VECTOR` (0xffff) or a number that is
//! not one of them, which QEMU turns into `NO_VECTOR`, and then gets no
//! interrupt for the queue. When the device notifies a configuration change
//! (`VirtioCore::write_config`), the ISR status gets its bits and, with MSI-X
//! enabled, the configuration vector (`msix_config`) is raised if the driver
//! set one. Without MSI-X a driver would see INTx, which is not modelled:
//! nothing is delivered then.
//!
//! Not modelled: the legacy interface, an access that is not aligned to its size, the PCI configuration access
//! capability's window (a write to the bytes of it is reported), the queue
//! reset and the notification data registers, and notifications with the wrong
//! offsets for queues that do not exist. The device may use DMA only while the
//! function's bus master bit is set; the transport reports it otherwise.

use super::msix::{Msi, Msix};
use super::pci::{BarKind, BarSpec, PciCapability, PciFunction, PciIds};
use serde::Deserialize;

use std::sync::atomic::Ordering;

use virtio_device::{VirtioDevice as _, WithDriverSelect};
use virtio_queue::QueueT;

use super::virtio::{
    STATUS_DRIVER, STATUS_DRIVER_OK, STATUS_FAILED, STATUS_FEATURES_OK,
    VirtioCore, VirtioDevice,
};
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

/// The value of a vector register that means no vector.
const NO_VECTOR: u16 = 0xffff;

/// The class code of a virtio entropy source (PCI "other"), and of a block
/// device (SCSI storage), as QEMU sets them.
pub const PCI_CLASS_OTHERS: u32 = 0x00_ff_00;
pub const PCI_CLASS_SCSI: u32 = 0x01_00_00;
/// A virtio network device (an Ethernet controller), as QEMU sets it.
pub const PCI_CLASS_NETWORK_ETHERNET: u32 = 0x02_00_00;
/// A virtio console (another communication device), as QEMU sets it.
pub const PCI_CLASS_COMMUNICATION_OTHER: u32 = 0x07_80_00;
/// A virtio keyboard (a keyboard controller), as QEMU sets it.
pub const PCI_CLASS_INPUT_KEYBOARD: u32 = 0x09_00_00;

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

/// `[[virtio_console_pci]]` in the KMiri config: a console
/// (`virtio_console.rs`) in slot `slot` of bus 0.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VirtioConsolePciConfigToml {
    pub slot: u8,
    /// The bytes the console receives.
    #[serde(default)]
    pub input: String,
    /// The input arrives once the driver has transmitted this text; at once
    /// if it is empty.
    #[serde(default)]
    pub input_after: String,
    /// The number of MSI-X vectors (QEMU's `vectors` property; QEMU's default
    /// for a console is 2, `dev/qemu-reference/pci-virtio-console`).
    #[serde(default = "default_console_vectors")]
    pub vectors: usize,
}

fn default_console_vectors() -> usize {
    2
}

/// `[[virtio_keyboard_pci]]` in the KMiri config: a keyboard
/// (`virtio_input.rs`) in slot `slot` of bus 0.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VirtioKeyboardPciConfigToml {
    pub slot: u8,
    /// What is typed on the keyboard, as for `[[virtio_keyboard]]`.
    #[serde(default)]
    pub input: Vec<super::virtio_input::VirtioKeyboardInputToml>,
    /// The number of MSI-X vectors (QEMU's `vectors` property).
    #[serde(default = "default_vectors")]
    pub vectors: usize,
}

/// `[[virtio_net_pci]]` in the KMiri config: a network device
/// (`virtio_net.rs`) in slot `slot` of bus 0.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VirtioNetPciConfigToml {
    pub slot: u8,
    /// The MAC address, as `52:54:00:12:34:56` (the default, QEMU's).
    #[serde(default = "super::virtio_net::default_mac")]
    pub mac: String,
    #[serde(default)]
    pub peer: super::virtio_net::VirtioNetPeer,
    /// The number of MSI-X vectors (QEMU's `vectors` property; QEMU's default
    /// for a network device with one queue pair is 4).
    #[serde(default = "default_net_vectors")]
    pub vectors: usize,
}

fn default_net_vectors() -> usize {
    4
}

/// `[[virtio_blk_pci]]` in the KMiri config: a block device (`virtio_blk.rs`)
/// of `capacity_sectors` sectors in slot `slot` of bus 0.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VirtioBlkPciConfigToml {
    pub slot: u8,
    /// The size of the disk; with `file`, by default the size of the image.
    #[serde(default)]
    pub capacity_sectors: u64,
    /// A disk image that the disk starts with, as for `[virtio_blk]`.
    #[serde(default)]
    pub file: Option<String>,
    #[serde(skip)]
    pub image: Option<Vec<u8>>,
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

pub struct VirtioPci {
    class: u32,
    core: VirtioCore,
    msix: Msix,
    config_vector: u16,
    queue_vectors: Vec<u16>,
}

impl VirtioPci {
    pub fn new(class: u32, delay: u64, vectors: usize, device: Box<dyn VirtioDevice>) -> Self {
        let core = VirtioCore::new("virtio-pci".to_string(), delay, device, None);
        let queue_vectors = vec![NO_VECTOR; core.registers.config.queues.len()];
        VirtioPci {
            class,
            core,
            msix: Msix::new(BAR_MSIX, vectors),
            config_vector: NO_VECTOR,
            queue_vectors,
        }
    }

    /// The driver wrote 0 to the status.
    fn reset(&mut self) {
        self.core.registers.ack_device_status(0);
        self.core.reset();
        self.config_vector = NO_VECTOR;
        self.queue_vectors.fill(NO_VECTOR);
        self.msix.reset();
    }

    /// The device used buffers of queue `queue` and wants to interrupt: the
    /// ISR status gets its bit, and with MSI-X enabled the queue's vector,
    /// if it has one, is raised.
    fn interrupt<'tcx>(&mut self, queue: usize, bus_master: bool) -> InterpResult<'tcx> {
        self.core.set_used_buffer();
        let vector = self.queue_vectors[queue];
        if self.msix.enabled() && vector != NO_VECTOR {
            self.msix.notify(usize::from(vector), bus_master)?;
        }
        interp_ok(())
    }

    /// The device notified a configuration change: with MSI-X enabled the
    /// configuration vector, if the driver set one, is raised.
    fn config_interrupt<'tcx>(&mut self, bus_master: bool) -> InterpResult<'tcx> {
        if self.msix.enabled() && self.config_vector != NO_VECTOR {
            self.msix.notify(usize::from(self.config_vector), bus_master)?;
        }
        interp_ok(())
    }

    fn common_read(&self, offset: u64) -> u64 {
        let registers = &self.core.registers;
        let page = |features: u64, select: u32| match select {
            0 => features & 0xffff_ffff,
            1 => features >> 32,
            _ => 0,
        };
        let queue = registers.selected_queue();
        match offset {
            0x00 => u64::from(registers.device_features_select()),
            0x04 => page(registers.device_features(), registers.device_features_select()),
            0x08 => u64::from(registers.driver_features_select()),
            0x0c => page(registers.driver_features(), registers.driver_features_select()),
            0x10 => u64::from(self.config_vector),
            0x12 => u64::from(registers.num_queues()),
            0x14 => u64::from(registers.device_status()),
            0x15 => u64::from(registers.config_generation()),
            0x16 => u64::from(registers.queue_select()),
            0x18 => queue.map_or(0, |q| u64::from(q.size())),
            0x1a => self
                .queue_vectors
                .get(usize::from(registers.queue_select()))
                .map_or(u64::from(NO_VECTOR), |&vector| u64::from(vector)),
            0x1c => queue.map_or(0, |q| u64::from(q.ready())),
            0x1e => u64::from(registers.queue_select()),
            0x20 => queue.map_or(0, |q| q.desc_table() & 0xffff_ffff),
            0x24 => queue.map_or(0, |q| q.desc_table() >> 32),
            0x28 => queue.map_or(0, |q| q.avail_ring() & 0xffff_ffff),
            0x2c => queue.map_or(0, |q| q.avail_ring() >> 32),
            0x30 => queue.map_or(0, |q| q.used_ring() & 0xffff_ffff),
            0x34 => queue.map_or(0, |q| q.used_ring() >> 32),
            _ => 0,
        }
    }

    /// Sets up the selected queue with `f`, under the conditions the MMIO
    /// layout of `virtio-device` checks (`update_queue_field`): after
    /// `FEATURES_OK`, before `DRIVER_OK`, for a queue that exists.
    fn update_queue<'tcx>(
        &mut self,
        what: &str,
        f: impl FnOnce(&mut virtio_queue::Queue),
    ) -> InterpResult<'tcx> {
        let registers = &mut self.core.registers;
        if !registers.check_device_status(STATUS_FEATURES_OK, STATUS_DRIVER_OK | STATUS_FAILED) {
            throw_unsup_format!(
                "virtio-pci: the driver set {what} of a queue with the status {:#x}; the device library takes it only after FEATURES_OK and before DRIVER_OK",
                registers.device_status()
            );
        }
        let select = registers.queue_select();
        let Some(queue) = registers.selected_queue_mut() else {
            throw_unsup_format!("virtio-pci: the driver set {what} of queue {select}, which does not exist");
        };
        f(queue);
        self.core.check()
    }

    fn common_write<'tcx>(&mut self, offset: u64, value: u64) -> InterpResult<'tcx> {
        let low = Some(value as u32);
        let high = low;
        let index = usize::from(self.core.registers.queue_select());
        match offset {
            0x00 => self.core.registers.set_device_features_select(value as u32),
            0x08 => self.core.registers.set_driver_features_select(value as u32),
            0x0c => {
                let registers = &mut self.core.registers;
                if !registers.check_device_status(STATUS_DRIVER, STATUS_FEATURES_OK | STATUS_FAILED) {
                    throw_unsup_format!(
                        "virtio-pci: the driver wrote its features with the status {:#x}; the device library takes them only after DRIVER and before FEATURES_OK",
                        registers.device_status()
                    );
                }
                let select = registers.driver_features_select();
                registers.set_driver_features(select, value as u32);
            }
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
                    self.core.write_status(value as u8, |registers, step| {
                        registers.ack_device_status(step)
                    })?;
                },
            0x16 => self.core.registers.set_queue_select(value as u16),
            0x18 => self.update_queue("the size", |queue| queue.set_size(value as u16))?,
            0x1c => {
                if value as u16 != 1 {
                    throw_unsup_format!(
                        "virtio-pci: a write of {:#x} to queue_enable; QEMU reports it as a device error",
                        value as u16
                    );
                }
                self.update_queue("the readiness", |queue| queue.set_ready(true))?;
            }
            0x20 => self.update_queue("the descriptor table", |q| q.set_desc_table_address(low, None))?,
            0x24 => self.update_queue("the descriptor table", |q| q.set_desc_table_address(None, high))?,
            0x28 => self.update_queue("the driver area", |q| q.set_avail_ring_address(low, None))?,
            0x2c => self.update_queue("the driver area", |q| q.set_avail_ring_address(None, high))?,
            0x30 => self.update_queue("the device area", |q| q.set_used_ring_address(low, None))?,
            0x34 => self.update_queue("the device area", |q| q.set_used_ring_address(None, high))?,
            0x3a =>
                if value as u16 == 1 && index < self.queue_vectors.len() {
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
            (ISR_OFFSET, None) => interp_ok(u64::from(
                self.core.registers.config.interrupt_status.swap(0, Ordering::SeqCst),
            )),
            (DEVICE_OFFSET, None) =>
                match self.core.config_read(within, size) {
                    Some(value) => interp_ok(value),
                    None => {
                        let mut data = vec![0u8; size as usize];
                        self.core.registers.read_config(within as usize, &mut data);
                        self.core.check()?;
                        let mut bytes = [0u8; 8];
                        bytes[..data.len()].copy_from_slice(&data);
                        interp_ok(u64::from_le_bytes(bytes))
                    }
                },
            (DEVICE_OFFSET, Some(value)) => {
                if self.core.write_config(within, &value.to_le_bytes()[..size as usize]) {
                    self.config_interrupt(bus_master)?;
                }
                interp_ok(0)
            }
            (NOTIFY_OFFSET, None) => interp_ok(0),
            (NOTIFY_OFFSET, Some(_)) => {
                let queue = (within / u64::from(NOTIFY_MULTIPLIER)) as usize;
                if queue < self.queue_vectors.len() && self.core.status() & STATUS_DRIVER_OK != 0 && !bus_master {
                    throw_unsup_format!(
                        "virtio-pci: the device would use DMA with the bus master bit of its command register clear, which KMiri does not model"
                    );
                }
                if self.core.notify(this, queue)? {
                    self.interrupt(queue, bus_master)?;
                }
                interp_ok(0)
            }
            // Writes to the ISR status.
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
    // The PCI configuration access capability names no BAR until the driver
    // writes one.
    bytes[4] = if cfg_type == CAP_PCI { 0 } else { BAR_VIRTIO };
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
