//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! The slab page under a live object is freed, then the object is freed.
//!
//! Expected: Undefined Behavior (the object was already freed).

#![allow(dead_code)]

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

unsafe extern "Rust" {
    fn kern_miri_object_born(ptr: *mut u8, size: usize, align: usize) -> *mut u8;
    fn kern_miri_object_died_layout(ptr: *mut u8, size: usize, align: usize) -> *mut u8;
    fn kern_miri_dealloc_pages(paddr: usize, count: usize);
}

/// A slab page at `DST` with 32-byte slots; slot 0 is free, with its
/// free-list link written through its address (which gives it the allocation
/// standing for the free slot). Returns the slot.
unsafe fn slab_slot() -> *mut u8 {
    unsafe {
        kern_miri_alloc_pages(DST, 1);
        kern_miri_retype_pages(DST, 1, TypedKind::Slab, 32);
        let slot = at(LINEAR + DST);
        slot.cast::<usize>().write(0);
        slot
    }
}

fn main() {
    unsafe {
        prepare_paging();
        let obj = kern_miri_object_born(slab_slot(), 24, 8);
        kern_miri_dealloc_pages(DST, 1);
        kern_miri_object_died_layout(obj, 24, 8); //~ ERROR: Undefined Behavior
    }
}
