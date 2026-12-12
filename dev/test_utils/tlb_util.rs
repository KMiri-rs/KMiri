//! A four-level page table for the TLB tests: page `i` of the user pages at
//! `U` is the level-1 entry `i`, set with `map`.

#![allow(dead_code)]

use std::ptr;

use super::utils::*;

unsafe extern "Rust" {
    pub fn kern_miri_dealloc_pages(paddr: usize, count: usize);
    pub fn kern_miri_tlb_flush_addr(vaddr: usize);
    pub fn kern_miri_tlb_flush_all(global: bool);
    fn kern_miri_copy_fallible(dst: *mut u8, src: *const u8, len: usize, fault: *mut [usize; 2]) -> usize;
}

pub const U: usize = 0x4000_0000;
pub const PAGE: usize = 0x1000;
pub const A: usize = SRC;
pub const B: usize = DST;
pub const PRESENT: usize = 1;
pub const WRITABLE: usize = 2;
pub const GLOBAL: usize = 0x100;

unsafe fn pte(table: usize, index: usize, value: usize) {
    ptr::with_exposed_provenance_mut::<usize>(KERNEL + table + index * 8).write(value);
}

/// Builds the page table, with the window at `LINEAR` as `prepare_paging`
/// does, and makes it the root. Frame A holds the byte 0xa0, frame B 0xb0.
pub unsafe fn prepare() {
    kern_miri_alloc_pages(PT, 4);
    kern_miri_retype_pages(PT, 4, TypedKind::PageTable, 8);
    let (pdpt, pd) = (PT + PAGE, PT + 2 * PAGE);
    pte(PT, (LINEAR >> 39) & 511, 0x81);
    pte(PT, (U >> 39) & 511, pdpt | PRESENT | WRITABLE);
    pte(pdpt, (U >> 30) & 511, pd | PRESENT | WRITABLE);
    pte(pd, (U >> 21) & 511, (PT + 3 * PAGE) | PRESENT | WRITABLE);
    kern_miri_alloc_pages(A, 1);
    kern_miri_alloc_pages(B, 1);
    kern_miri_write_bytes(A, &0xa0u8, 1);
    kern_miri_write_bytes(B, &0xb0u8, 1);
    kern_miri_set_root_page_table(PT);
}

/// Sets the entry of user page `page`: `entry` is a frame and flags, or 0.
pub unsafe fn map(page: usize, entry: usize) {
    pte(PT + 3 * PAGE, page, entry);
}

/// Reads the first byte of user page `page`.
pub fn read(page: usize) -> u8 {
    let (mut byte, mut fault) = (0u8, [0usize; 2]);
    let done = unsafe { kern_miri_copy_fallible(&mut byte, at(U + page * PAGE), 1, &mut fault) };
    assert_eq!((done, fault), (1, [0, 0]));
    byte
}

/// Writes the first byte of user page `page`.
pub fn write(page: usize, byte: u8) {
    let mut fault = [0usize; 2];
    let done = unsafe { kern_miri_copy_fallible(at(U + page * PAGE), &byte, 1, &mut fault) };
    assert_eq!((done, fault), (1, [0, 0]));
}
