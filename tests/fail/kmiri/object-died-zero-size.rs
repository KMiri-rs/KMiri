//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! `kern_miri_object_died` with the size 0 for an object that has another: 0 does not mean
//! that the size is unknown.
//!
//! Expected: Undefined Behavior (incorrect layout on deallocation).

#![allow(dead_code)]

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

unsafe extern "Rust" {
    fn kern_miri_object_born(ptr: *mut u8, size: usize, align: usize) -> *mut u8;
    fn kern_miri_object_died(ptr: *mut u8, size: usize, align: usize) -> *mut u8;
    fn kern_miri_dealloc_pages(paddr: usize, count: usize);
}

/// A slab page at `DST` with 32-byte slots, a block of its own
/// (`kern_miri_pool_born`); slot 0 is free, with its free-list link written
/// through its address. Returns the slot.
unsafe fn slab_slot() -> *mut u8 {
    unsafe {
        kern_miri_alloc_pages(DST, 1);
        kern_miri_pool_born(at(KERNEL + DST), 0x1000, 0x1000);
        let slot = at(LINEAR + DST);
        slot.cast::<usize>().write(0);
        slot
    }
}

fn main() {
    unsafe {
        prepare_paging();
        let obj = kern_miri_object_born(slab_slot(), 24, 8);
        kern_miri_object_died(obj, 0, 8); //~ ERROR: incorrect layout on deallocation
    }
}
