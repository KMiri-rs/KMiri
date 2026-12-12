//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! An object that starts in a pool and ends past it (see pool-born-objects).

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/pool_born.rs"]
mod pool_born;

use pool_born::*;

fn main() {
    unsafe {
        pool();
        kern_miri_object_born(block(POOL_SIZE - 16), 32, 8); //~ ERROR: is not inside the pool
    }
}
