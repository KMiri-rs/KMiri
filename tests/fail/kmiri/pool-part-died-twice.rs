//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! A page of a block goes back to the page allocator twice
//! (`kern_miri_pool_part_died`): a double free.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/pool_born.rs"]
mod pool_born;

use pool_born::*;

fn main() {
    unsafe {
        pool();
        kern_miri_pool_part_died(block(0x1000), 0x1000);
        kern_miri_pool_part_died(block(0x1000), 0x1000); //~ ERROR: not in a live pool
    }
}
