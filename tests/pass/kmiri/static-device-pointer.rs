//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-mmio-empty.toml
//! A pointer to device memory built by a constant initializer has no provenance, yet device
//! memory may be accessed through it: the provenance of such a pointer is irrelevant.

use std::ptr::NonNull;

const BASE: usize = 0x100_1000;

struct Device {
    base: NonNull<u32>,
}

unsafe impl Sync for Device {}

static DEVICE: Device = Device { base: NonNull::new(BASE as *mut u32).unwrap() };

/// An integer that equals a device address still reads as an integer.
static ADDR: usize = BASE;

fn main() {
    assert_eq!(ADDR + 5, BASE + 5);
    let base = DEVICE.base.as_ptr();
    unsafe {
        assert_eq!(base.read_volatile(), u32::from_le_bytes(*b"virt"));
        base.add(0x70 / 4).write_volatile(0);
    }
}
