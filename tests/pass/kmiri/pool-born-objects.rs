//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! A kernel with layered allocators announces a block of its page allocator
//! as a pool (`kern_miri_pool_born`). The owner of the block uses it through
//! addresses; an allocator of smaller objects hands out objects from it, each
//! announced with `kern_miri_object_born`, anywhere in the pool. An address
//! in an object resolves to the object and one beside it to the pool.
//!
//! An allocator that keeps a header in the block it carves objects from
//! reaches the whole block through a reference made from its address, also
//! while an object starts at that address.
//!
//! After `kern_miri_pool_died` the block can be handed out again.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/pool_born.rs"]
mod pool_born;

use pool_born::*;

/// A slab page: object slots, then the allocator's header.
#[repr(C)]
struct SlabPage {
    slots: [std::mem::MaybeUninit<u8>; 0xfc0],
    used: [u64; 8],
}

fn main() {
    unsafe {
        pool();
        // The block as a whole, by address.
        block(0x1800).cast::<u64>().write(9);
        assert_eq!(block(0x1800).cast::<u64>().read(), 9);

        // An object in the middle of the pool, and the pool around it.
        let object = kern_miri_object_born(block(0x40), 24, 8).cast::<u64>();
        object.write(7);
        block(0x38).cast::<u64>().write(1);
        block(0x58).cast::<u64>().write(2);
        assert_eq!(block(0x40).cast::<u64>().read(), 7);
        assert_eq!(block(0x38).cast::<u64>().read() + block(0x58).cast::<u64>().read(), 3);

        // An object where the pool starts: the allocator still reaches its
        // header through a reference to the whole page.
        let first = kern_miri_object_born(block(0), 64, 8).cast::<u64>();
        first.write(5);
        let page = &mut *block(0).cast::<SlabPage>();
        page.used[0] = 0b11;
        assert_eq!(block(0xfc0).cast::<u64>().read(), 0b11);
        assert_eq!(first.read(), 5);
        assert_eq!(block(0).cast::<u64>().read(), 5, "an access that fits is to the object");

        // Two blocks next to each other are two pools: the address where the
        // first one ends belongs to it when a range ends there.
        utils::kern_miri_alloc_pages(utils::DST + POOL_SIZE, 1);
        kern_miri_pool_born(block(POOL_SIZE), 0x1000, 0x1000);
        assert_eq!(block(POOL_SIZE).offset_from(block(POOL_SIZE - 0x40)), 0x40);
        block(POOL_SIZE).write(1);
        kern_miri_pool_died(block(POOL_SIZE), 0x1000);

        // The objects go back to their allocator, which links them into its
        // free list through the pool.
        let freed = kern_miri_object_died(first.cast(), LAYOUT_UNKNOWN, LAYOUT_UNKNOWN);
        freed.cast::<usize>().write(0);
        kern_miri_object_died(object.cast(), LAYOUT_UNKNOWN, LAYOUT_UNKNOWN);

        kern_miri_pool_died(block(0), POOL_SIZE);
        kern_miri_dealloc_pages(utils::DST, 2);
        utils::kern_miri_alloc_pages(utils::DST, 2);
        kern_miri_pool_born(block(0), POOL_SIZE, 0x1000);
        block(0).cast::<u64>().write(1);
    }
}
