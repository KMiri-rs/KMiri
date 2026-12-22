//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! The allocator hands out memory that a live object has, in a block over scattered frames.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/vmap.rs"]
mod vmap;

use vmap::*;

fn main() {
    unsafe {
        frames();
        let heap = block(0x3000);
        kern_miri_object_born(heap.add(0xff0), 0x20, 16);
        kern_miri_object_born(heap.add(0x1000), 0x20, 16); //~ ERROR: overlaps the live object
    }
}
