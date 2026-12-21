//! For the DMA tests: two pages that are next to each other in virtual memory
//! and not in physical memory, on top of `prepare_paging`.

use super::utils::*;

/// The two pages, `A` and then `B`.
pub const PAGES: usize = 0x4000_0000;
/// Physical addresses.
pub const A: usize = DST + 0x2000;
pub const B: usize = DST;

/// Maps the two pages, with a page table for them in the three pages after
/// the root, and zeroes them and the page after `A` in physical memory.
pub unsafe fn map_scattered_pages() {
    unsafe {
        let tables = [PT, PT + 0x1000, PT + 0x2000, PT + 0x3000];
        kern_miri_alloc_pages(tables[1], 3);
        kern_miri_pool_born(at(KERNEL + tables[1]), 0x3000, 0x1000);
        let set = |table: usize, index: usize, frame: usize| {
            at(KERNEL + table + index * 8).cast::<usize>().write(frame | 3)
        };
        for (level, shift) in [(0, 39), (1, 30), (2, 21)] {
            set(tables[level], (PAGES >> shift) & 511, tables[level + 1]);
        }
        set(tables[3], 0, A);
        set(tables[3], 1, B);
        kern_miri_alloc_pages(DST, 4);
        zero_frames(DST, 4);
    }
}
