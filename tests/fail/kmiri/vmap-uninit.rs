//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! A vmap object (see vmap) keeps the initialization state of its frames:
//! a byte that was never written is uninitialized, through the object and
//! through the linear mapping of its frame.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/vmap.rs"]
mod vmap;

use vmap::*;

fn main() {
    unsafe {
        frames();
        linear(1, 0).cast::<u64>().write(1);
        let object = kern_miri_vmap_born(utils::at(VM), 0x3000);
        assert_eq!(object.add(0x1000).cast::<u64>().read(), 1);
        let _ = linear(1, 8).cast::<u64>().read(); //~ ERROR: uninitialized
    }
}
