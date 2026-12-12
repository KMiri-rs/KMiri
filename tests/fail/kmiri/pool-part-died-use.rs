//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! The second page of a two-page block went back to the page allocator
//! (`kern_miri_pool_part_died`): reading it is a use-after-free, while the
//! first page is still live.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/pool_born.rs"]
mod pool_born;

use pool_born::*;

fn main() {
    unsafe {
        pool();
        block(0x1010).cast::<u64>().write(2);
        kern_miri_pool_part_died(block(0x1000), 0x1000);
        block(0x10).cast::<u64>().write(1);
        block(0x1010).cast::<u64>().read(); //~ ERROR: dangling
    }
}
