//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! The program ends between `kern_miri_object_realloc_begin` and
//! `kern_miri_object_realloc_end` (a kernel that powers off, or panics, inside
//! its allocator): KMiri ends as after any other program.

#![allow(dead_code)]

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

unsafe extern "Rust" {
    fn kern_miri_object_born(ptr: *mut u8, size: usize, align: usize) -> *mut u8;
    fn kern_miri_object_realloc_begin(ptr: *mut u8) -> *mut u8;
}

fn main() {
    unsafe {
        prepare_paging();
        kern_miri_alloc_pages(DST, 1);
        kern_miri_pool_born(at(LINEAR + DST), 0x1000, 0x1000);
        let obj = kern_miri_object_born(at(LINEAR + DST), 0x100, 0x10);
        kern_miri_object_realloc_begin(obj);
    }
}
