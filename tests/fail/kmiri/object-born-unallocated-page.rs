//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! The allocator hands out a block on a page that was never allocated.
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
}

fn main() {
    unsafe {
        prepare_paging();
        kern_miri_object_born(at(LINEAR + DST), 24, 8); //~ ERROR: unsupported operation
    }
}
