//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! A volatile load or store at an address that maps outside RAM (RAM is
//! 128 MiB here) and has no device behind it: the bus floats. A load reads all
//! ones for the width of the access and a store is dropped, which is what a
//! driver sees natively when no device is present. This is what
//! `kern_miri_mmio_read` and `kern_miri_mmio_write` do (`mmio-floating-bus.rs`);
//! a kernel's `IoMem` can use the volatile accesses it uses natively.
//!
//! An address that maps to RAM is accessed like any other memory.

use std::ptr;

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

/// QEMU microvm's first virtio-mmio slot, above RAM.
const DEVICE: usize = 0xfeb0_0000;

fn main() {
    unsafe {
        prepare_paging();

        let dev = ptr::with_exposed_provenance_mut::<u8>(LINEAR + DEVICE);
        assert_eq!(dev.read_volatile(), 0xff);
        assert_eq!(dev.cast::<u16>().read_volatile(), 0xffff);
        assert_eq!(dev.cast::<u32>().read_volatile(), 0xffff_ffff);
        assert_eq!(dev.cast::<u64>().read_volatile(), u64::MAX);
        // A type that is not an integer, at an address computed as an integer.
        let mac = ptr::with_exposed_provenance::<[u8; 6]>(LINEAR + DEVICE + 1);
        assert_eq!(mac.read_volatile(), [0xff; 6]);
        // Stores are dropped: reading back still sees the floating bus.
        dev.cast::<u32>().write_volatile(0x1234_5678);
        assert_eq!(dev.cast::<u32>().read_volatile(), 0xffff_ffff);

        // RAM is ordinary memory.
        let mut ram: u32 = 0;
        let ram = &raw mut ram;
        ram.write_volatile(0x1234_5678);
        assert_eq!(ram.read_volatile(), 0x1234_5678);
        assert_eq!(ram.cast::<u8>().read_volatile(), 0x78);
    }
}
