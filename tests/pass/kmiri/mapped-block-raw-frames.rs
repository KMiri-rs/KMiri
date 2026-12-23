//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! Frames that belong to no block yet, mapped in another order than they have in
//! physical memory: the block is over the frames that are mapped, also when the
//! frame behind the first one is allocated too.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/vmap.rs"]
mod vmap;

use vmap::*;

fn main() {
    unsafe {
        frames();
        for i in 0..FRAMES.len() {
            kern_miri_pool_died(linear(i, 0), 0x1000);
        }
        utils::kern_miri_alloc_pages(FRAMES[0] + 0x1000, 1);
        let heap = block(0x2000);
        heap.add(0x1008).cast::<u64>().write(9);
        assert_eq!(linear(1, 8).cast::<u64>().read(), 9);
        kern_miri_pool_died(heap, 0x2000);
        // The frames are raw memory again, and keep what the block held.
        assert_eq!(linear(1, 8).cast::<u64>().read_volatile(), 9);
    }
}
