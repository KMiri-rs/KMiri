//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! An access past the end of an object in a block over scattered frames.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/vmap.rs"]
mod vmap;

use vmap::*;

fn main() {
    unsafe {
        frames();
        let heap = block(0x3000);
        let a = kern_miri_object_born(heap.add(0xff0), 0x20, 16);
        a.add(0x20).write(1); //~ ERROR: beyond the end of the allocation
    }
}
