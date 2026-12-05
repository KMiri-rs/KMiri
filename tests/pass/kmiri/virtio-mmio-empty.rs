//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-mmio-empty.toml -Zmiri-permissive-provenance
//! A VirtIO MMIO transport with no device attached, as QEMU's `virt` machine
//! has them: a driver finds the magic value and version 2, and device ID 0.

use std::ptr::{read_volatile, write_volatile};

const BASE: usize = 0x100_1000;

fn reg(offset: usize) -> u32 {
    unsafe { read_volatile((BASE + offset) as *const u32) }
}

fn main() {
    assert_eq!(reg(0x000), u32::from_le_bytes(*b"virt"));
    assert_eq!(reg(0x004), 2);
    assert_eq!(reg(0x008), 0);
    assert_eq!(reg(0x00c), u32::from_le_bytes(*b"QEMU"));
    // Every other register reads 0, and writes are ignored.
    unsafe { write_volatile((BASE + 0x070) as *mut u32, 0xff) };
    assert_eq!(reg(0x070), 0);
    assert_eq!(reg(0x1fc), 0);
}
