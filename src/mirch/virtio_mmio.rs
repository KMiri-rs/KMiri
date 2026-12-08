//! The virtio MMIO transport (VIRTIO 1.3, section 4.2.2, the version 2
//! register layout) on the device bus (`bus.rs`), for the devices in
//! `virtio_blk.rs`, `virtio_rng.rs` and `virtio_gpu.rs`. The virtqueues, the
//! handshake and what the device does with the buffers are in `virtio.rs`.
//!
//! The registers behave as in QEMU's `hw/virtio/virtio-mmio.c` (non-legacy):
//! the device features are what the device offers; a queue's `QueueNumMax`
//! is its maximum size and its size starts there; `QueueNum`, `QueueReady`
//! and the queue addresses apply to the queue `QueueSel` selects; writing 0
//! to `Status` resets the device. Registers are accessed 4 bytes at a time;
//! the configuration space from 0x100 is the device's. Other registers
//! (shared memory, queue reset) are not modelled and are reported.
//!
//! After the device uses buffers the transport sets the used-buffer bit of
//! `InterruptStatus`; `InterruptACK` clears bits. While a bit is set the
//! transport drives its interrupt line, which goes to source `irq` of the
//! PLIC (`plic.rs`) or pin `irq` of the I/O APIC (`ioapic.rs`) if the config
//! names one; otherwise a driver can only poll. Setting a bit, and
//! acknowledging some bits while others stay set, asserts the line again, as
//! QEMU's `virtio_mmio_update_irq` does.

use super::bus::{Device, DeviceAccess};
use super::virtio::{Queue, VirtioCore, VirtioDevice};
use crate::*;

/// The size of the register window: the registers up to 0x100, then the
/// configuration space.
pub const VIRTIO_MMIO_WINDOW: u64 = 0x200;

const MAGIC_VALUE: u32 = 0x7472_6976;
const VERSION: u32 = 2;
/// QEMU's vendor ID, as on QEMU's virtio-mmio devices.
const VENDOR_ID: u32 = 0x554d_4551;
const INTERRUPT_USED_BUFFER: u32 = 1;

pub struct VirtioMmio {
    base_addr: u64,
    irq: Option<u32>,
    core: VirtioCore,
    device_features_sel: u32,
    driver_features_sel: u32,
    queue_sel: u32,
    interrupt_status: u32,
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
        VirtioMmio {
            base_addr,
            irq,
            core: VirtioCore::new(format!("virtio-mmio at {base_addr:#x}"), delay, device),
            device_features_sel: 0,
            driver_features_sel: 0,
            queue_sel: 0,
            interrupt_status: 0,
            asserts: 0,
        }
    }

    fn reset(&mut self) {
        self.core.reset();
        self.device_features_sel = 0;
        self.driver_features_sel = 0;
        self.queue_sel = 0;
        self.interrupt_status = 0;
    }

    fn selected(&mut self) -> Option<&mut Queue> {
        self.core.queues.get_mut(self.queue_sel as usize)
    }

    /// The device used buffers and the driver wants to hear of it.
    fn raise(&mut self) {
        self.interrupt_status |= INTERRUPT_USED_BUFFER;
        self.asserts += 1;
    }

    fn read_register<'tcx>(&mut self, offset: u64, size: u64) -> InterpResult<'tcx, u64> {
        if offset >= 0x100 {
            return interp_ok(self.core.device().read_config(offset - 0x100, size));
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
            0x008 => self.core.device().device_id(),
            0x00c => VENDOR_ID,
            0x010 =>
                match self.device_features_sel {
                    0 => self.core.device().features() as u32,
                    1 => (self.core.device().features() >> 32) as u32,
                    _ => 0,
                },
            0x034 => self.selected().map_or(0, |queue| queue.max),
            0x044 => u32::from(self.selected().is_some_and(|queue| queue.ready)),
            0x060 => self.interrupt_status,
            0x070 => self.core.status,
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
                    0 => set_low(&mut self.core.driver_features),
                    1 => set_high(&mut self.core.driver_features),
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
            0x050 =>
                if self.core.notify(this, value as usize)? {
                    self.raise();
                },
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
                    self.core.set_status(value)?;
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
        self.core.next_event()
    }

    fn advance<'tcx>(&mut self, this: &mut MiriInterpCx<'tcx>, now: u64) -> InterpResult<'tcx> {
        for _ in self.core.advance(this, now)? {
            self.raise();
        }
        interp_ok(())
    }
}
