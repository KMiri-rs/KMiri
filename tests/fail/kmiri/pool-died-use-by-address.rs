//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! A block that went back to the page allocator and is used again through its
//! address (see pool-born-objects): no pool is there any more.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/pool_born.rs"]
mod pool_born;

use pool_born::*;

fn main() {
    unsafe {
        pool();
        block(0x10).cast::<u64>().write(1);
        kern_miri_pool_died(block(0), POOL_SIZE);
        block(0x10).cast::<u64>().read(); //~ ERROR: Undefined Behavior
    }
}
