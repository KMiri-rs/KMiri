//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! An object ends with any part of its block that goes back to the page
//! allocator (`kern_miri_pool_died`), here the one that it runs into.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/pool_born.rs"]
mod pool_born;

use pool_born::*;

fn main() {
    unsafe {
        pool();
        let object = kern_miri_object_born(block(0xff8), 16, 8).cast::<u64>();
        object.add(1).write(4);
        kern_miri_pool_died(block(0x1000), 0x1000);
        object.add(1).read(); //~ ERROR: has been freed
    }
}
