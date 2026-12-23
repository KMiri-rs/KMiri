//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! An allocator that hands out objects from a block over frames that do not
//! follow each other: the objects lie across the frames, are reached through
//! the frames' linear mapping as well, and can be freed and handed out again.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/vmap.rs"]
mod vmap;

use vmap::*;

static TARGET: u64 = 42;

fn main() {
    unsafe {
        frames();
        let heap = block(0x3000);
        // The allocator's own list in the block.
        heap.cast::<usize>().write(VM + 0x100);
        // Across the boundary of the first two pages.
        let a = kern_miri_object_born(heap.add(0xff0), 0x40, 16);
        assert_eq!(a.addr(), VM + 0xff0);
        for i in 0..8 {
            a.cast::<u64>().add(i).write(i as u64);
        }
        a.add(8).cast::<*const u64>().write(&raw const TARGET);
        assert_eq!(**a.add(8).cast::<*const u64>(), 42);
        // The same bytes through the linear mapping of each frame, and by address.
        assert_eq!(linear(0, 0xff0).cast::<u64>().read(), 0);
        assert_eq!(linear(1, 0x10).cast::<u64>().read(), 4);
        linear(1, 0x18).cast::<u64>().write(55);
        assert_eq!(a.cast::<u64>().add(5).read(), 55);
        assert_eq!(utils::at(VM + 0x1008).cast::<u64>().read(), 3);
        // A second one right behind it.
        let b = kern_miri_object_born(heap.add(0x1030), 0x10, 16);
        b.write(9);
        // The first goes back; the allocator writes its list there.
        let free = kern_miri_object_died(a, 0x40, 16);
        free.cast::<usize>().write(0);
        assert_eq!(b.read(), 9);
        let a = kern_miri_object_born(heap.add(0xff8), 0x20, 8);
        a.cast::<u64>().write(1);
        // An access from the start of an object past its end is the allocator's.
        let first = kern_miri_object_born(heap, 8, 8);
        first.cast::<u64>().write(2);
        assert_eq!(utils::at(VM).cast::<u32>().read(), 2);
        kern_miri_object_died(first, 8, 8);
        kern_miri_object_died(b, 0x10, 16);
        // The block goes back with an object in it.
        kern_miri_pool_died(heap, 0x3000);
        for i in 0..3 {
            kern_miri_pool_died(linear(i, 0), 0x1000);
            kern_miri_dealloc_pages(FRAMES[i], 1);
        }
    }
}
