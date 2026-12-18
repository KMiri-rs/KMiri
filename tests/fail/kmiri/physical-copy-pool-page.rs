//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! The pages of a pool are not raw memory: `kern_miri_copy_untyped`, which
//! moves raw bytes, does not reach under the pool.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

unsafe extern "Rust" {
    fn kern_miri_pool_born(ptr: *mut u8, size: usize, align: usize);
}

fn main() {
    unsafe {
        prepare_paging();
        kern_miri_alloc_pages(SRC, 1);
        kern_miri_alloc_pages(DST, 1);
        kern_miri_zero(SRC, 1);
        kern_miri_pool_born(at(LINEAR + SRC), 0x1000, 0x1000);
        kern_miri_copy_untyped(LINEAR + DST, LINEAR + SRC, 1); //~ ERROR: untyped physical copy
    }
}
