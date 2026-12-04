//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! A kernel with a page table hands out objects from slab slots and from
//! untyped pages. An object born in a free slab slot replaces the allocation
//! that stood for the free slot; after it dies, the allocator writes the
//! free-list link again and the slot is handed out to an object of another
//! size. An object on untyped pages spans pages and is reached through its
//! pointer and through its address.
//!
//! Expected: runs cleanly.

#![allow(dead_code)]

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

unsafe extern "Rust" {
    fn kern_miri_object_born(ptr: *mut u8, size: usize, align: usize) -> *mut u8;
    fn kern_miri_object_died_layout(ptr: *mut u8, size: usize, align: usize) -> *mut u8;
    fn kern_miri_dealloc_pages(paddr: usize, count: usize);
}

/// Untyped pages for large objects, after the slab page at `DST`.
const DST2: usize = DST + 0x1000;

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
        let slot = slab_slot();
        let obj = kern_miri_object_born(slot, 24, 8).cast::<u64>();
        obj.add(2).write(7);
        assert_eq!(obj.add(2).read(), 7);
        let freed = kern_miri_object_died_layout(obj.cast(), 24, 8);
        freed.cast::<usize>().write(0);
        let again = kern_miri_object_born(slot, 32, 8).cast::<u64>();
        again.add(3).write(9);
        assert_eq!(again.add(3).read(), 9);
        kern_miri_object_died_layout(again.cast(), 32, 8);

        kern_miri_alloc_pages(DST2, 2);
        let large = kern_miri_object_born(at(LINEAR + DST2), 5000, 8);
        large.add(4999).write(1);
        assert_eq!(at(LINEAR + DST2 + 4999).read(), 1);
        kern_miri_object_died_layout(large, 5000, 8);
        kern_miri_dealloc_pages(DST2, 2);
    }
}
