//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! An object on a page that went back to the page allocator
//! (`kern_miri_pool_part_died`) ended with the page.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/pool_born.rs"]
mod pool_born;

use pool_born::*;

fn main() {
    unsafe {
        pool();
        let object = kern_miri_object_born(block(0x1100), 16, 8).cast::<u64>();
        object.write(4);
        kern_miri_pool_part_died(block(0x1000), 0x1000);
        object.read(); //~ ERROR: has been freed
    }
}
