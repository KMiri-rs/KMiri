//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! The same virtual range is handed out twice, over scattered frames.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/vmap.rs"]
mod vmap;

use vmap::*;

fn main() {
    unsafe {
        frames();
        block(0x3000);
        kern_miri_pool_born(utils::at(VM + 0x1000), 0x1000, 0x1000); //~ ERROR: overlaps the live pool
    }
}
