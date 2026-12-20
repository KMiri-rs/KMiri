//! Register access to the local APIC of the `lapic-*` tests, at its default
//! address, through the window at `LINEAR` of the `physical_copy` fixture.

#![allow(dead_code)]

use super::utils::*;

/// The physical address of the local APIC's registers (`[lapic]` default).
pub const LAPIC: usize = 0xfee0_0000;

pub const ID: usize = 0x20;
pub const VERSION: usize = 0x30;
pub const SVR: usize = 0xf0;
pub const IRR: usize = 0x200;
pub const ICR_LOW: usize = 0x300;
pub const ICR_HIGH: usize = 0x310;
pub const LVT_TIMER: usize = 0x320;
pub const INITIAL_COUNT: usize = 0x380;
pub const CURRENT_COUNT: usize = 0x390;
pub const DIVIDE: usize = 0x3e0;

pub const SVR_ENABLE: u32 = 1 << 8;
pub const LVT_MASKED: u32 = 1 << 16;
pub const LVT_PERIODIC: u32 = 1 << 17;
/// The divide configuration that counts every bus cycle.
pub const DIVIDE_BY_1: u32 = 0xb;

pub fn read(reg: usize) -> u32 {
    unsafe { at(LINEAR + LAPIC + reg).cast::<u32>().read_volatile() }
}

pub fn write(reg: usize, value: u32) {
    unsafe { at(LINEAR + LAPIC + reg).cast::<u32>().write_volatile(value.into()) }
}

/// Whether `vector` is pending on this CPU, from the request register.
pub fn requested(vector: u8) -> bool {
    read(IRR + 0x10 * (vector as usize / 32)) & 1 << (vector % 32) != 0
}
