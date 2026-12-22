//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! A frame of a live mapped block (see vmap) must not go back to the page
//! allocator: the kernel still reaches it through the object.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/vmap.rs"]
mod vmap;

use vmap::*;

fn main() {
    unsafe {
        frames();
        let _object = block(0x3000);
        kern_miri_pool_died(linear(1, 0), 0x1000); //~ ERROR: goes back to the page allocator while the live pool
    }
}
