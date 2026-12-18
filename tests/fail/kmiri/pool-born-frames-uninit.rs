//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! Page frames that become a pool keep their initialization state: a frame
//! that nothing was written to is uninitialized in the pool as well.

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
        kern_miri_pool_born(at(LINEAR + SRC), 0x1000, 0x1000);
        let _value = at(LINEAR + SRC).cast::<u64>().read(); //~ ERROR: uninitialized
    }
}
