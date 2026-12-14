//! Port access to the real-time clock of the `rtc-*` tests.

#![allow(dead_code)]

unsafe extern "Rust" {
    pub fn kern_miri_port_read(port: u16, size: usize) -> u32;
    pub fn kern_miri_port_write(port: u16, size: usize, value: u32);
}

/// The index port and the data port.
pub const INDEX: u16 = 0x70;
pub const DATA: u16 = 0x71;

pub const SECONDS: u8 = 0x00;
pub const SECONDS_ALARM: u8 = 0x01;
pub const MINUTES: u8 = 0x02;
pub const MINUTES_ALARM: u8 = 0x03;
pub const HOURS: u8 = 0x04;
pub const HOURS_ALARM: u8 = 0x05;
pub const DAY_OF_WEEK: u8 = 0x06;
pub const DAY_OF_MONTH: u8 = 0x07;
pub const MONTH: u8 = 0x08;
pub const YEAR: u8 = 0x09;
pub const REG_A: u8 = 0x0a;
pub const REG_B: u8 = 0x0b;
pub const REG_C: u8 = 0x0c;
pub const REG_D: u8 = 0x0d;
pub const CENTURY: u8 = 0x32;
/// IBM's century byte, which stands for `CENTURY`.
pub const IBM_CENTURY: u8 = 0x37;

/// The time bytes, from the seconds to the century.
pub const TIME: [u8; 8] =
    [SECONDS, MINUTES, HOURS, DAY_OF_WEEK, DAY_OF_MONTH, MONTH, YEAR, CENTURY];

pub const UIP: u8 = 0x80;
pub const SET: u8 = 0x80;
pub const PIE: u8 = 0x40;
pub const AIE: u8 = 0x20;
pub const UIE: u8 = 0x10;
pub const DM: u8 = 0x04;
pub const H24: u8 = 0x02;
pub const IRQF: u8 = 0x80;
pub const PF: u8 = 0x40;
pub const AF: u8 = 0x20;
pub const UF: u8 = 0x10;

pub fn inb(port: u16) -> u8 {
    unsafe { kern_miri_port_read(port, 1) as u8 }
}

pub fn outb(port: u16, value: u8) {
    unsafe { kern_miri_port_write(port, 1, value.into()) }
}

pub fn read(index: u8) -> u8 {
    outb(INDEX, index);
    inb(DATA)
}

pub fn write(index: u8, value: u8) {
    outb(INDEX, index);
    outb(DATA, value);
}

/// The BCD value after `bcd`, modulo 60: the seconds a second later.
pub fn next_second(bcd: u8) -> u8 {
    let next = ((bcd >> 4) * 10 + (bcd & 0xf) + 1) % 60;
    (next / 10) << 4 | next % 10
}

/// The time-stamp counter: the machine clock, in nanoseconds.
pub fn tsc() -> u64 {
    unsafe { core::arch::x86_64::_rdtsc() }
}
