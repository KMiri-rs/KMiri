//! The virtio MMIO transport (VIRTIO 1.3, section 4.2.2, the version 2
//! register layout) on the device bus (`bus.rs`), for the devices in
//! `virtio_blk.rs`, `virtio_rng.rs` and `virtio_gpu.rs`.
//!
//! The register layout is rust-vmm's `virtio-device` (`VirtioMmioDevice`), on
//! the state the core keeps (`virtio.rs`). What a driver does that it ignores
//! (a register that does not exist, a 2-byte access to a register, a status
//! change out of order, an invalid queue size) it only logs; KMiri reports it
//! (`rvmm_log.rs`). KMiri adds what the library leaves to the machine:
//!
//! - the bus: an access must be in the window and of an integer type;
//! - the status as QEMU takes it (`VirtioCore::write_status`);
//! - when the device acts and what it does with the buffers (`virtio.rs`);
//! - the interrupt line: after the device uses buffers the used-buffer bit of
//!   `InterruptStatus` is set, unless the driver asked for no interrupt
//!   (`VIRTQ_AVAIL_F_NO_INTERRUPT`, which `virtio-queue` does not model, or
//!   the event index, which it does). While a bit is set the transport drives
//!   its interrupt line, to source `irq` of the PLIC (`plic.rs`) or pin `irq`
//!   of the I/O APIC (`ioapic.rs`). Setting a bit, and acknowledging some bits
//!   while others stay set, asserts the line again, as QEMU's
//!   `virtio_mmio_update_irq` does. A device's notification of a configuration
//!   change (`VirtioCore::write_config`) sets bits and asserts the line too;
//! - three things in which the library's registers differ from QEMU's
//!   `hw/virtio/virtio-mmio.c`, found by running the same accesses on QEMU
//!   (`dev/qemu-reference/riscv-virtio-mmio`,
//!   `tests/pass/kmiri/qemu-ref-riscv-virtio-mmio.rs`): `VendorID` reads
//!   "QEMU"; `QueueNumMax` reads 1024 for every queue that exists, whatever
//!   size the device made it, and the driver may give the queue any size up
//!   to that; and the two feature selectors have one bit, so that any value
//!   but 0 selects the second word.

use virtio_device::VirtioMmioDevice;

use super::bus::{Device, DeviceAccess};
use super::virtio::{VirtioCore, VirtioDevice};
use crate::*;

/// The size of the register window: the registers up to 0x100, then the
/// configuration space.
pub const VIRTIO_MMIO_WINDOW: u64 = 0x200;

const VENDOR_ID: u64 = 0x00c;
/// "QEMU".
const VENDOR_QEMU: u32 = 0x554d_4551;
const DEVICE_FEATURES_SEL: u64 = 0x014;
const DRIVER_FEATURES_SEL: u64 = 0x024;
/// QEMU's `VIRTQUEUE_MAX_SIZE`.
const QUEUE_NUM_MAX: u32 = 1024;
const INTERRUPT_ACK: u64 = 0x064;
const QUEUE_NOTIFY: u64 = 0x050;
const STATUS: u64 = 0x070;
/// The start of the configuration space.
const CONFIG: u64 = 0x100;

pub struct VirtioMmio {
    base_addr: u64,
    irq: Option<u32>,
    core: VirtioCore,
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
        let core = VirtioCore::new(
            format!("virtio-mmio at {base_addr:#x}"),
            delay,
            device,
            Some(QUEUE_NUM_MAX),
        );
        VirtioMmio { base_addr, irq, core, asserts: 0 }
    }

    /// The device used buffers and the driver wants to hear of it.
    fn raise(&mut self) {
        self.core.set_used_buffer();
        self.asserts += 1;
    }
}

impl Device for VirtioMmio {
    fn does_dma(&self) -> bool {
        true
    }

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
                self.core.label
            );
        }
        if let Some(ty) = access.ty
            && !ty.is_integral()
        {
            throw_unsup_format!(
                "{}: a volatile access of type `{ty}` at {addr:#x}; only integer accesses are modelled",
                self.core.label
            );
        }
        let offset = addr - self.base_addr;
        let mut data = vec![0u8; size as usize];
        match value {
            None => {
                if offset >= CONFIG
                    && let Some(value) = self.core.config_read(offset - CONFIG, size)
                {
                    return interp_ok(value);
                }
                self.core.registers.read(offset, &mut data);
                self.core.check()?;
                if offset == VENDOR_ID && size == 4 {
                    data.copy_from_slice(&VENDOR_QEMU.to_le_bytes());
                }
                let mut bytes = [0u8; 8];
                bytes[..data.len()].copy_from_slice(&data);
                interp_ok(u64::from_le_bytes(bytes))
            }
            Some(value) => {
                data.copy_from_slice(&value.to_le_bytes()[..size as usize]);
                if offset == STATUS && value != 0 {
                    self.core.write_status(value as u8, |registers, step| {
                        let mut data = vec![0u8; size as usize];
                        data[0] = step;
                        registers.write(STATUS, &data);
                    })?;
                    return interp_ok(0);
                }
                if matches!(offset, DEVICE_FEATURES_SEL | DRIVER_FEATURES_SEL) && value != 0 {
                    data.fill(0);
                    data[0] = 1;
                }
                let before = self.core.interrupt_status();
                self.core.registers.write(offset, &data);
                self.core.check()?;
                if offset >= CONFIG && self.core.write_config(offset - CONFIG, &data) {
                    self.asserts += 1;
                }
                if offset == INTERRUPT_ACK && before != 0 && self.core.interrupt_status() != 0 {
                    // QEMU sets the line to whether a bit is still set: a bit
                    // left set asserts it again.
                    self.asserts += 1;
                }
                if offset == STATUS && value == 0 {
                    self.core.reset();
                }
                if offset == QUEUE_NOTIFY {
                    for index in std::mem::take(&mut self.core.registers.notified) {
                        if self.core.notify(this, usize::from(index))? {
                            self.raise();
                        }
                    }
                }
                interp_ok(0)
            }
        }
    }

    fn irq_line(&self) -> Option<u32> {
        self.irq
    }

    fn irq_asserts(&self) -> u64 {
        self.asserts
    }

    fn next_event(&self) -> Option<u64> {
        self.core.next_event()
    }

    fn advance<'tcx>(&mut self, this: &mut MiriInterpCx<'tcx>, now: u64) -> InterpResult<'tcx> {
        for _ in self.core.advance(this, now)? {
            self.raise();
        }
        interp_ok(())
    }
}
