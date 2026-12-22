//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! The allocator hands out memory past the end of a block over scattered frames.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/vmap.rs"]
mod vmap;

use vmap::*;

fn main() {
    unsafe {
        frames();
        let heap = block(0x2000);
        kern_miri_object_born(heap.add(0x1ff0), 0x20, 16); //~ ERROR: is not inside the pool
    }
}
