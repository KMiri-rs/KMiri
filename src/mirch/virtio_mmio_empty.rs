//! A VirtIO MMIO transport with no device behind it, at the address that a
//! `[[virtio_mmio_empty]]` entry in the KMiri config gives, on the device bus
//! (`bus.rs`).
//!
//! QEMU's `virt` machines always have their VirtIO MMIO transports, whether or
//! not a device is attached to them; a driver probes each one and finds the
//! device ID 0 ("no device") on the empty ones. This is such a transport, in
//! the non-legacy layout (version 2): `MagicValue` (offset 0x000) reads
//! "virt", `Version` (0x004) reads 2, `DeviceID` (0x008) reads 0 and
//! `VendorID` (0x00c) reads "QEMU". Every other register reads 0, and writes
//! are ignored.

use serde::Deserialize;

use super::bus::{Device, DeviceAccess};
use super::virtio_mmio::VIRTIO_MMIO_WINDOW;
use crate::*;

/// `[[virtio_mmio_empty]]` in the KMiri config.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VirtioMmioEmptyConfigToml {
    /// Physical address of the register window.
    pub base_addr: u64,
    /// The number of its interrupt line (`irq.rs`), which stays inactive.
    pub irq: u32,
}

const MAGIC_VALUE: u32 = 0x7472_6976;
const VERSION: u32 = 2;
const VENDOR_QEMU: u32 = 0x554d_4551;

/// The value of the 4-byte register at `offset`.
fn register_value(offset: u64) -> u32 {
    match offset {
        0x000 => MAGIC_VALUE,
        0x004 => VERSION,
        0x00c => VENDOR_QEMU,
        _ => 0,
    }
}

pub struct VirtioMmioEmpty {
    base_addr: u64,
    irq: u32,
}

impl VirtioMmioEmpty {
    pub fn new(config: &VirtioMmioEmptyConfigToml) -> Self {
        Self { base_addr: config.base_addr, irq: config.irq }
    }
}

impl Device for VirtioMmioEmpty {
    fn window(&self) -> (u64, u64) {
        (self.base_addr, VIRTIO_MMIO_WINDOW)
    }

    fn irq_line(&self) -> u32 {
        self.irq
    }

    fn irq_active(&self) -> bool {
        false
    }

    fn access<'tcx>(
        &mut self,
        _this: &mut MiriInterpCx<'tcx>,
        access: &DeviceAccess<'tcx>,
        value: Option<u64>,
    ) -> InterpResult<'tcx, u64> {
        let (base, addr, size) = (self.base_addr, access.paddr, access.size);
        let offset = addr.wrapping_sub(base);
        if addr < base
            || access.end() > base + VIRTIO_MMIO_WINDOW
            || size != 4
            || !offset.is_multiple_of(4)
            || access.ty.is_some_and(|ty| !ty.is_integral())
        {
            let ty = access.ty.map_or_else(|| format!("u{}", 8 * size), |ty| ty.to_string());
            throw_unsup_format!(
                "VirtIO MMIO transport at {base:#x}: a {size}-byte access of type `{ty}` at {addr:#x}; only aligned 4-byte integer accesses to its registers are modelled"
            );
        }
        interp_ok(if value.is_none() { u64::from(register_value(offset)) } else { 0 })
    }
}
