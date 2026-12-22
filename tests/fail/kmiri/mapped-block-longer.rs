//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! An allocator hands out a live block again, and claims more bytes than it has.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/vmap.rs"]
mod vmap;

use vmap::*;

fn main() {
    unsafe {
        frames();
        block(0x1000);
        kern_miri_pool_born(utils::at(VM), 0x2000, 0x1000); //~ ERROR: overlaps the live pool
    }
}
