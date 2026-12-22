//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! An object cannot lie in two blocks with memory between them that is in none.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/vmap.rs"]
mod vmap;

use vmap::*;

fn main() {
    unsafe {
        frames();
        let heap = block(0x1000);
        kern_miri_pool_born(heap.wrapping_add(0x2000), 0x1000, 0x1000);
        kern_miri_object_born(heap.add(0xff8), 0x1010, 8); //~ ERROR: not inside the pool
    }
}
