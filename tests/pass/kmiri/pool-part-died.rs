//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! A page allocator takes a block back in parts: a block of two pages, one
//! page at a time (`kern_miri_pool_part_died`). What is left of the block
//! stays usable, the page that went back can be handed out again as a block
//! of its own, and the allocation of the first block ends with its last part.
//! Two blocks that were handed out one by one can also go back at once.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/pool_born.rs"]
mod pool_born;

use pool_born::*;

fn main() {
    unsafe {
        pool();
        block(0x10).cast::<u64>().write(1);
        block(0x1010).cast::<u64>().write(2);
        // A reference into the first page, held while the second one goes back.
        let kept = &mut *block(0x20).cast::<u64>();
        *kept = 3;

        // The second page goes back, with an object on it.
        let object = kern_miri_object_born(block(0x1100), 16, 8).cast::<u64>();
        object.write(4);
        kern_miri_pool_part_died(block(0x1000), 0x1000);
        kern_miri_dealloc_pages(utils::DST + 0x1000, 1);
        assert_eq!(block(0x10).cast::<u64>().read(), 1);
        assert_eq!(*kept, 3);
        // Up to the last byte that is left.
        block(0xff8).cast::<u64>().write(5);

        // The page is handed out again, as a block of its own.
        utils::kern_miri_alloc_pages(utils::DST + 0x1000, 1);
        kern_miri_pool_born(block(0x1000), 0x1000, 0x1000);
        block(0x1010).cast::<u64>().write(6);
        assert_eq!(block(0x1010).cast::<u64>().read(), 6);
        assert_eq!(block(0xff8).cast::<u64>().read(), 5);

        // What is left of the first block goes back: as the pool that starts there.
        kern_miri_pool_died(block(0));
        kern_miri_dealloc_pages(utils::DST, 1);
        assert_eq!(block(0x1010).cast::<u64>().read(), 6);

        // Two blocks, handed out one by one, go back at once.
        utils::kern_miri_alloc_pages(utils::DST, 1);
        kern_miri_pool_born(block(0), 0x1000, 0x1000);
        block(0).cast::<u64>().write(7);
        kern_miri_pool_part_died(block(0), POOL_SIZE);
        kern_miri_dealloc_pages(utils::DST, 2);

        // And the pages are one block again.
        utils::kern_miri_alloc_pages(utils::DST, 2);
        kern_miri_pool_born(block(0), POOL_SIZE, 0x1000);
        block(0xffc).cast::<[u8; 8]>().write([8; 8]);
        assert_eq!(block(0xffc).cast::<[u8; 8]>().read(), [8; 8]);
    }
}
