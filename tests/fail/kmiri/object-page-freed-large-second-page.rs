//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! A two-page object on untyped pages; only its second page is freed. The
//! object ends with it, though it starts on a page that stays allocated.
//!
//! Expected: Undefined Behavior (use-after-free) at the access to the first page.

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

fn main() {
    unsafe {
        prepare_paging();
        kern_miri_alloc_pages(DST2, 2);
        let large = kern_miri_object_born(at(LINEAR + DST2), 8192, 8);
        kern_miri_dealloc_pages(DST2 + 0x1000, 1);
        large.read(); //~ ERROR: Undefined Behavior
    }
}
