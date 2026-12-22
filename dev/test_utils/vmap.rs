//! Fixture of the `vmap*` and `mapped-block*` tests, on top of the `physical_copy` one: three
//! frames that a page allocator handed out one by one (each a pool), mapped
//! at consecutive pages from `VM` on, in another order than in physical
//! memory and with a gap: the frame of the second page lies below the one of
//! the first, and the frame after the first one in physical memory is no part
//! of the range.

#![allow(dead_code)]

use std::ptr;

pub use super::utils::kern_miri_pool_born;
use super::utils::*;

unsafe extern "Rust" {
    pub fn kern_miri_object_born(ptr: *mut u8, size: usize, align: usize) -> *mut u8;
    pub fn kern_miri_object_died(ptr: *mut u8, size: usize, align: usize) -> *mut u8;
    pub fn kern_miri_pool_died(ptr: *mut u8, size: usize);
    pub fn kern_miri_dealloc_pages(paddr: usize, count: usize);
}

/// The virtual range of the block.
pub const VM: usize = 0xffff_c900_0000_0000;
/// The frame of each page from `VM` on.
pub const FRAMES: [usize; 3] = [DST + 0x3000, DST + 0x1000, DST + 0x6000];
/// The last page-table page, which maps `VM`.
const PTE_PAGE: usize = PT + 0x3000;

unsafe fn pte(table: usize, index: usize, value: usize) {
    unsafe { ptr::with_exposed_provenance_mut::<usize>(KERNEL + table + index * 8).write(value) };
}

/// The frame `i` through the kernel's linear mapping, `offset` bytes in.
pub fn linear(i: usize, offset: usize) -> *mut u8 {
    at(LINEAR + FRAMES[i] + offset)
}

/// Announces the first `size` bytes from `VM` on as one block, and returns its address.
pub unsafe fn block(size: usize) -> *mut u8 {
    unsafe { kern_miri_pool_born(at(VM), size, 0x1000) };
    at(VM)
}

/// Maps page `i` from `VM` on to `paddr`.
pub unsafe fn map(i: usize, paddr: usize) {
    unsafe { pte(PTE_PAGE, ((VM >> 12) & 511) + i, paddr | 3) };
}

/// Leaves page `i` from `VM` on unmapped.
pub unsafe fn unmap(i: usize) {
    unsafe { pte(PTE_PAGE, ((VM >> 12) & 511) + i, 0) };
}

/// The page tables, the frames (handed out by a page allocator) and the
/// mapping of the frames at `VM`.
pub unsafe fn frames() {
    unsafe {
        prepare_paging();
        kern_miri_alloc_pages(PT + 0x1000, 3);
        kern_miri_pool_born(at(KERNEL + PT + 0x1000), 3 * 0x1000, 0x1000);
        pte(PT, (VM >> 39) & 511, (PT + 0x1000) | 3);
        pte(PT + 0x1000, (VM >> 30) & 511, (PT + 0x2000) | 3);
        pte(PT + 0x2000, (VM >> 21) & 511, PTE_PAGE | 3);
        for (i, &frame) in FRAMES.iter().enumerate() {
            kern_miri_alloc_pages(frame, 1);
            kern_miri_pool_born(at(LINEAR + frame), 0x1000, 0x1000);
            map(i, frame);
        }
    }
}
