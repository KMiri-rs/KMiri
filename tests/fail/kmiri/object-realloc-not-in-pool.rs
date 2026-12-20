//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! `kern_miri_object_realloc_begin` on an object on untyped pages: between
//! `begin` and `end` the allocator would reach the block through a pool, and
//! there is none.
//!
//! Expected: unsupported operation.

#![allow(dead_code)]

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

unsafe extern "Rust" {
    fn kern_miri_object_born(ptr: *mut u8, size: usize, align: usize) -> *mut u8;
    fn kern_miri_object_died_layout(ptr: *mut u8, size: usize, align: usize) -> *mut u8;
    fn kern_miri_dealloc_pages(paddr: usize, count: usize);
    fn kern_miri_object_realloc_begin(ptr: *mut u8) -> *mut u8;
}

fn main() {
    unsafe {
        prepare_paging();
        kern_miri_alloc_pages(DST, 1);
        let obj = kern_miri_object_born(at(LINEAR + DST), 0x1000, 0x1000);
        kern_miri_object_realloc_begin(obj); //~ ERROR: unsupported operation
    }
}
