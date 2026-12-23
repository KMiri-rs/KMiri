//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! Every page of a mapped block (see vmap) must be mapped when it is announced.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/vmap.rs"]
mod vmap;

use vmap::*;

fn main() {
    unsafe {
        frames();
        unmap(1);
        kern_miri_pool_born(utils::at(VM), 0x3000, 0x1000); //~ ERROR: is not mapped at
    }
}
