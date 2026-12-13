//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! After `kern_miri_vmap_died` the vmap object (see vmap) is gone: a pointer
//! to it is dangling, as one to a freed heap object.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/vmap.rs"]
mod vmap;

use vmap::*;

fn main() {
    unsafe {
        frames();
        let object = kern_miri_vmap_born(utils::at(VM), 0x3000);
        object.cast::<u64>().write(1);
        kern_miri_vmap_died(object);
        let _ = object.cast::<u64>().read(); //~ ERROR: has been freed
    }
}
