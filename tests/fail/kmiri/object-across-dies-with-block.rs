//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! An object that lies in two blocks ends with the first of them that goes back.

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
        object.write_bytes(1, 16);
        kern_miri_pool_died(heap.add(0x1000), 0x1000);
        object.read(); //~ ERROR: has been freed
    }
}
