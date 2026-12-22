//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! The first block of a heap lies in physical memory as it is, its frames follow each
//! other. The next one, mapped behind it, is of a frame elsewhere. An object can lie
//! across the two; before and after it, the first block is as any other.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/vmap.rs"]
mod vmap;

use vmap::*;

/// Two frames that follow each other and are in no block, and one elsewhere.
const FIRST: usize = utils::DST + 0x8000;
const NEXT: usize = utils::DST + 0xb000;

unsafe extern "Rust" {
    fn kern_miri_object_realloc_begin(ptr: *mut u8) -> *mut u8;
    fn kern_miri_object_realloc_end(
        old: *mut u8,
        new: *mut u8,
        size: usize,
        align: usize,
    ) -> *mut u8;
}

fn main() {
    unsafe {
        frames();
        utils::kern_miri_alloc_pages(FIRST, 2);
        utils::kern_miri_alloc_pages(NEXT, 1);
        for (i, frame) in [FIRST, FIRST + 0x1000, NEXT].into_iter().enumerate() {
            map(i, frame);
        }
        let heap = block(0x2000);
        let a = kern_miri_object_born(heap.add(0x100), 16, 8);
        a.cast::<u64>().write(7);
        kern_miri_pool_born(heap.add(0x2000), 0x1000, 0x1000);
        let b = kern_miri_object_born(heap.add(0x1ff8), 16, 8);
        b.cast::<[u64; 2]>().write([8, 9]);
        // Objects of the first block, made before and during: also through the linear mapping.
        let c = kern_miri_object_born(heap.add(0x200), 8, 8);
        c.cast::<u64>().write(10);
        assert_eq!(utils::at(utils::LINEAR + FIRST + 0x200).cast::<u64>().read(), 10);
        assert_eq!(utils::at(utils::LINEAR + NEXT).cast::<u64>().read(), 9);
        assert_eq!(a.cast::<u64>().read(), 7);
        kern_miri_object_died(b, 16, 8);
        assert_eq!((a.cast::<u64>().read(), c.cast::<u64>().read()), (7, 10));
        // Only a block that lies in memory as it is can do this.
        let old = kern_miri_object_realloc_begin(c);
        let c = kern_miri_object_realloc_end(old, old, 32, 8);
        assert_eq!(c.cast::<u64>().read(), 10);
        // The blocks end one after the other, and with them what lies across.
        kern_miri_object_born(heap.add(0x1ff0), 32, 8);
        kern_miri_pool_died(heap.add(0x2000), 0x1000);
        assert_eq!(c.cast::<u64>().read(), 10);
        kern_miri_pool_died(heap, 0x2000);
    }
}
