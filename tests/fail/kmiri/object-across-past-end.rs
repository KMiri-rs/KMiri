//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! An access past the end of an object that lies in two blocks.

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
        let object = kern_miri_object_born(heap.add(0xff8), 16, 8);
        object.add(16).write(1); //~ ERROR: Undefined Behavior
    }
}
