//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! A block that goes back to the page allocator twice (see pool-born-objects).

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/pool_born.rs"]
mod pool_born;

use pool_born::*;

fn main() {
    unsafe {
        pool();
        kern_miri_pool_died(block(0), POOL_SIZE);
        kern_miri_pool_died(block(0), POOL_SIZE); //~ ERROR: not in a live pool
    }
}
