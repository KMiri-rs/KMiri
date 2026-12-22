//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! An object in the second of two blocks overlaps one that reaches into it from the first.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/vmap.rs"]
mod vmap;

use vmap::*;

fn main() {
    unsafe {
        frames();
        let heap = block(0x1000);
        kern_miri_pool_born(heap.add(0x1000), 0x1000, 0x1000);
        kern_miri_object_born(heap.add(0xff8), 16, 8);
        kern_miri_object_born(heap.add(0x1000), 8, 8); //~ ERROR: overlaps the live object
    }
}
