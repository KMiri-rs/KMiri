//! Register access to the HPET of the `hpet-*` tests, at its default address,
//! through the window at `LINEAR` of the `physical_copy` fixture.

#![allow(dead_code)]

use super::utils::*;

unsafe extern "Rust" {
    pub fn kern_miri_mmio_read(ptr: *const u8, size: usize) -> u64;
    pub fn kern_miri_mmio_write(ptr: *mut u8, size: usize, value: u64);
}

/// The physical address of the HPET's registers (`[hpet]` default).
pub const HPET: usize = 0xfed0_0000;

pub const CAPABILITIES: usize = 0x000;
pub const CONFIG: usize = 0x010;
pub const COUNTER: usize = 0x0f0;
pub const ENABLE: u64 = 1 << 0;
pub const LEGACY: u64 = 1 << 1;

pub const TN_ENABLE: u64 = 1 << 2;
pub const TN_PERIODIC: u64 = 1 << 3;
pub const TN_SETVAL: u64 = 1 << 6;
/// The reset value of a timer's configuration: it can be periodic, is 64 bits
/// wide, and can route to pins 2, 8 and 16 to 23.
pub const TN_RESET: u64 = 0x00ff_0104_0000_0030;

/// The configuration and the comparator register of timer `n`.
pub fn timer(n: usize) -> (usize, usize) {
    (0x100 + 0x20 * n, 0x108 + 0x20 * n)
}

/// The route field of a timer's configuration for I/O APIC pin `pin`.
pub fn route(pin: u64) -> u64 {
    pin << 9
}

pub fn read(reg: usize) -> u64 {
    unsafe { kern_miri_mmio_read(at(LINEAR + HPET + reg), 8) }
}

pub fn write(reg: usize, value: u64) {
    unsafe { kern_miri_mmio_write(at(LINEAR + HPET + reg), 8, value) }
}

pub fn read32(reg: usize) -> u32 {
    unsafe { kern_miri_mmio_read(at(LINEAR + HPET + reg), 4) as u32 }
}
