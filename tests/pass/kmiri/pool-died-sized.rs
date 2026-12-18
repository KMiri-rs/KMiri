//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! `kern_miri_pool_died(ptr, size)`: `size` bytes of a block go back to the
//! page allocator, a part of the block or all of it. What is left of the
//! block stays usable.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::{DST, LINEAR, at, kern_miri_alloc_pages, prepare_paging};

unsafe extern "Rust" {
    fn kern_miri_pool_born(ptr: *mut u8, size: usize, align: usize);
    fn kern_miri_pool_died(ptr: *mut u8, size: usize);
    fn kern_miri_dealloc_pages(paddr: usize, count: usize);
}

const POOL_SIZE: usize = 0x2000;

/// The address `offset` bytes into the block, as an allocator computes it.
fn block(offset: usize) -> *mut u8 {
    at(LINEAR + DST + offset)
}

fn main() {
    unsafe {
        prepare_paging();
        kern_miri_alloc_pages(DST, 2);
        kern_miri_pool_born(block(0), POOL_SIZE, 0x1000);
        block(0x10).cast::<u64>().write(1);
        block(0x1010).cast::<u64>().write(2);

        // A part: the second page.
        kern_miri_pool_died(block(0x1000), 0x1000);
        kern_miri_dealloc_pages(DST + 0x1000, 1);
        assert_eq!(block(0x10).cast::<u64>().read(), 1);
        block(0xff8).cast::<u64>().write(3);

        // The rest.
        kern_miri_pool_died(block(0), 0x1000);
        kern_miri_dealloc_pages(DST, 1);

        // A block at once.
        kern_miri_alloc_pages(DST, 2);
        kern_miri_pool_born(block(0), POOL_SIZE, 0x1000);
        block(0xffc).cast::<[u8; 8]>().write([8; 8]);
        assert_eq!(block(0xffc).cast::<[u8; 8]>().read(), [8; 8]);
        kern_miri_pool_died(block(0), POOL_SIZE);
        kern_miri_dealloc_pages(DST, 2);
    }
}
