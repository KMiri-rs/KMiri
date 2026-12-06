//! Register access to the I/O APIC of the `ioapic-*` tests, at its default
//! address, on top of the `virtio_blk` fixture.

#![allow(dead_code)]

use super::utils::*;

/// The physical address of the I/O APIC's registers (`[ioapic]` default).
pub const IOAPIC: usize = 0xfec0_0000;

pub unsafe fn ioapic_read(reg: u32) -> u32 {
    unsafe {
        kern_miri_mmio_write(at(LINEAR + IOAPIC), 4, reg.into());
        kern_miri_mmio_read(at(LINEAR + IOAPIC + 0x10), 4) as u32
    }
}

pub unsafe fn ioapic_write(reg: u32, value: u32) {
    unsafe {
        kern_miri_mmio_write(at(LINEAR + IOAPIC), 4, reg.into());
        kern_miri_mmio_write(at(LINEAR + IOAPIC + 0x10), 4, value.into());
    }
}

/// The register of the low half of the redirection entry of `pin`.
pub fn rte(pin: u32) -> u32 {
    0x10 + 2 * pin
}
