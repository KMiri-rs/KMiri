//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! A block that was never handed out by the page allocator
//! (`kern_miri_alloc_pages`) cannot become a pool.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

unsafe extern "Rust" {
    fn kern_miri_pool_born(ptr: *mut u8, size: usize, align: usize);
}

fn main() {
    unsafe {
        prepare_paging();
        kern_miri_pool_born(at(LINEAR + SRC), 0x1000, 0x1000); //~ ERROR: while the expected should be Untyped
    }
}
