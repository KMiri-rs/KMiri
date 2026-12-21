//! Devices whose interrupt lines a test raises: the two virtio keyboards of
//! `irq-lines.toml`. Once its driver has set DRIVER_OK, a write to the
//! configuration space of a keyboard is a configuration change, which its
//! interrupt status shows until the driver acknowledges it there.

#![allow(dead_code)]

use std::ptr::with_exposed_provenance_mut;

/// The device on line 3.
pub const DEV3: usize = 0x1000_2000;
/// The device on line 7, at the lower address.
pub const DEV7: usize = 0x1000_1000;

fn write<T>(addr: usize, value: T) {
    unsafe { with_exposed_provenance_mut::<T>(addr).write_volatile(value) }
}

/// Brings the device up, with no queue.
pub fn init(device: usize) {
    write(device + 0x070, 0u32);
    write(device + 0x070, 1u32 | 2);
    write(device + 0x024, 1u32);
    write(device + 0x020, 1u32);
    write(device + 0x070, 1u32 | 2 | 8);
    write(device + 0x070, 1u32 | 2 | 8 | 4);
}

/// Raises the line of the device.
pub fn raise(device: usize) {
    write(device + 0x100, 0u8);
}

/// Acknowledges the interrupt at the device, which lowers its line.
pub fn clear(device: usize) {
    write(device + 0x064, 3u32);
}
