//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! `kern_miri_object_died` with only one of size and alignment given.
//!
//! Expected: unsupported (give both, or neither).

#![allow(dead_code)]

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

/// For both size and alignment, when who frees is not told the layout.
const LAYOUT_UNKNOWN: usize = usize::MAX;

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
        kern_miri_object_died(obj, 24, LAYOUT_UNKNOWN); //~ ERROR: only one of size and alignment unknown
    }
}
