//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! The page table must still map a mapped block (see vmap) to its frames when
//! the kernel announces that it unmaps it.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/vmap.rs"]
mod vmap;

use vmap::*;

fn main() {
    unsafe {
        frames();
        let object = block(0x3000);
        map(2, FRAMES[0] + 0x1000);
        kern_miri_pool_died(object, 0x3000); //~ ERROR: the page table changed under the live pool
    }
}
