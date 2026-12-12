//! Port access to the i8042 keyboard controller of the `i8042-*` tests.

#![allow(dead_code)]

unsafe extern "Rust" {
    pub fn kern_miri_port_read(port: u16, size: usize) -> u32;
    pub fn kern_miri_port_write(port: u16, size: usize, value: u32);
}

/// The status register: the output buffer is full.
pub const OBF: u8 = 0x01;
/// The status register: the byte in the output buffer is from the mouse.
pub const MOUSE_OBF: u8 = 0x20;
/// The status register with the output buffer empty.
pub const IDLE: u8 = 0x1c;

pub fn status() -> u8 {
    unsafe { kern_miri_port_read(0x64, 1) as u8 }
}

/// Takes the byte in the output buffer.
pub fn data() -> u8 {
    unsafe { kern_miri_port_read(0x60, 1) as u8 }
}

/// A controller command.
pub fn command(command: u8) {
    unsafe { kern_miri_port_write(0x64, 1, command.into()) }
}

/// The parameter of the last controller command, or a byte for the keyboard.
pub fn send(byte: u8) {
    unsafe { kern_miri_port_write(0x60, 1, byte.into()) }
}

/// A byte for the mouse.
pub fn send_mouse(byte: u8) {
    command(0xd4);
    send(byte);
}

/// Sets the mode byte.
pub fn set_mode(mode: u8) {
    command(0x60);
    send(mode);
}
