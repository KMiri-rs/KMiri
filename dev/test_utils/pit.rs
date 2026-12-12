//! Port access to the PIT of the `pit-*` tests.

#![allow(dead_code)]

unsafe extern "Rust" {
    pub fn kern_miri_port_read(port: u16, size: usize) -> u32;
    pub fn kern_miri_port_write(port: u16, size: usize, value: u32);
}

/// The port of the control word.
pub const CONTROL: u16 = 0x43;
/// The port with the gate (bit 0) and the output (bit 5) of channel 2.
pub const SPEAKER: u16 = 0x61;

pub fn inb(port: u16) -> u8 {
    unsafe { kern_miri_port_read(port, 1) as u8 }
}

pub fn outb(port: u16, value: u8) {
    unsafe { kern_miri_port_write(port, 1, value.into()) }
}

/// Sets `channel` to `mode`, read and written low byte then high byte, and
/// loads `count`.
pub fn program(channel: u8, mode: u8, count: u16) {
    outb(CONTROL, channel << 6 | 3 << 4 | mode << 1);
    let [low, high] = count.to_le_bytes();
    outb(0x40 + u16::from(channel), low);
    outb(0x40 + u16::from(channel), high);
}

/// Latches and reads the counter of `channel`.
pub fn counter(channel: u8) -> u16 {
    outb(CONTROL, channel << 6);
    let port = 0x40 + u16::from(channel);
    u16::from_le_bytes([inb(port), inb(port)])
}

/// The status byte of `channel`, through the read-back command: the output
/// in bit 7, the access in bits 4 and 5, the mode in bits 1 to 3.
pub fn status(channel: u8) -> u8 {
    outb(CONTROL, 0xe0 | 2 << channel);
    inb(0x40 + u16::from(channel))
}

/// The time-stamp counter: the machine clock, in nanoseconds.
pub fn tsc() -> u64 {
    unsafe { core::arch::x86_64::_rdtsc() }
}
