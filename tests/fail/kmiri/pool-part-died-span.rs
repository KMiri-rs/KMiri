//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! The second page of a two-page block went back to the page allocator
//! (`kern_miri_pool_part_died`): an access that starts in the first page
//! and reaches into the second one is a use-after-free.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/pool_born.rs"]
mod pool_born;

use pool_born::*;

fn main() {
    unsafe {
        pool();
        kern_miri_pool_part_died(block(0x1000), 0x1000);
        block(0xff8).cast::<u64>().write(1);
        block(0xffc).cast::<[u8; 8]>().write([1; 8]); //~ ERROR: took the memory
    }
}
