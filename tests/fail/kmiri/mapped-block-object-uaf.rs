//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! An object in a block over scattered frames is used after it was freed.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/vmap.rs"]
mod vmap;

use vmap::*;

fn main() {
    unsafe {
        frames();
        let heap = block(0x3000);
        let a = kern_miri_object_born(heap.add(0xff0), 0x40, 16);
        a.write(1);
        kern_miri_object_died(a, 0x40, 16);
        kern_miri_object_born(heap.add(0xff0), 0x40, 16).write(2);
        let _ = a.read(); //~ ERROR: has been freed
    }
}
