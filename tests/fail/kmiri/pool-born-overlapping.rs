//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! A page allocator that hands out a page it already handed out: the second
//! pool overlaps the first one (see pool-born-objects).

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/pool_born.rs"]
mod pool_born;

use pool_born::*;

fn main() {
    unsafe {
        pool();
        kern_miri_pool_born(block(0x1000), 0x1000, 0x1000); //~ ERROR: overlaps the live pool
    }
}
