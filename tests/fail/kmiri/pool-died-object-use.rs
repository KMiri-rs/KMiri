//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! An object that is still in a pool when the pool goes back to the page
//! allocator ends with it (see pool-born-objects): using it afterwards is a
//! use-after-free.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/pool_born.rs"]
mod pool_born;

use pool_born::*;

fn main() {
    unsafe {
        pool();
        let object = kern_miri_object_born(block(0x40), 24, 8).cast::<u64>();
        object.write(7);
        kern_miri_pool_died(block(0), POOL_SIZE);
        object.read(); //~ ERROR: has been freed
    }
}
