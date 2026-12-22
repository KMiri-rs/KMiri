//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! The block goes back with an object in it, which is used afterwards.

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
        a.write(1);
        kern_miri_pool_died(heap, 0x3000);
        let _ = a.read(); //~ ERROR: has been freed
    }
}
