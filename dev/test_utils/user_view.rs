//! Fixture of the `user-view*` tests, on top of the `physical_copy` one: an
//! address space whose user pages `U` and `U + 0x1000` are the frames `A` and
//! `B`, which the page allocator handed out one by one (each a pool). `B` lies
//! below `A` in physical memory. A second address space maps the same user
//! pages to the frames `C` and `D`.

#![allow(dead_code)]

use std::ptr;

use super::utils::*;

unsafe extern "Rust" {
    pub fn kern_miri_pool_born(ptr: *mut u8, size: usize, align: usize);
    pub fn kern_miri_pool_died(ptr: *mut u8, size: usize);
    pub fn kern_miri_user_step(
        ctx: usize,
        pc: *mut usize,
        prev_ret: usize,
        out: *mut [usize; 7],
    ) -> usize;
}

/// The user pages.
pub const U: usize = 0x4000_0000;
/// The frames of the first address space, and of the second one.
pub const A: usize = DST;
pub const B: usize = SRC;
pub const C: usize = DST + 0x2000;
pub const D: usize = DST + 0x4000;
/// A frame that no address space maps yet.
pub const E: usize = DST + 0x6000;
/// Two frames that no address space maps yet, which the page allocator
/// handed out as one block (one pool).
pub const F: usize = DST + 0x8000;
const USER_RW: usize = 1 | 2 | 4;
/// The page tables: four pages from `PT` on for the first address space,
/// four from `PT2` on for the second one.
const PT2: usize = PT + 0x4000;

unsafe fn pte(table: usize, index: usize, value: usize) {
    unsafe { ptr::with_exposed_provenance_mut::<usize>(KERNEL + table + index * 8).write(value) };
}

/// The frame `frame` through the kernel's linear mapping of physical memory,
/// `offset` bytes in.
pub fn phys(frame: usize, offset: usize) -> *mut u8 {
    at(LINEAR + frame + offset)
}

/// Maps user page `i` of the first address space to `frame`.
pub unsafe fn map(i: usize, frame: usize) {
    unsafe { pte(PT + 0x3000, ((U >> 12) & 511) + i, frame | USER_RW) };
}

/// Leaves user page `i` of the first address space unmapped.
pub unsafe fn unmap(i: usize) {
    unsafe { pte(PT + 0x3000, ((U >> 12) & 511) + i, 0) };
}

unsafe fn space(root: usize, frames: [usize; 2]) {
    unsafe {
        kern_miri_alloc_pages(root, 4);
        kern_miri_retype_pages(root, 4, TypedKind::PageTable, 8);
        // The linear mapping: one huge entry maps physical memory at `LINEAR`.
        pte(root, (LINEAR >> 39) & 511, 0x81);
        pte(root, (U >> 39) & 511, (root + 0x1000) | USER_RW);
        pte(root + 0x1000, (U >> 30) & 511, (root + 0x2000) | USER_RW);
        pte(root + 0x2000, (U >> 21) & 511, (root + 0x3000) | USER_RW);
        for (i, frame) in frames.into_iter().enumerate() {
            pte(root + 0x3000, ((U >> 12) & 511) + i, frame | USER_RW);
        }
    }
}

/// The two address spaces and their frames; the first one is current.
pub unsafe fn user_spaces() {
    unsafe {
        space(PT, [A, B]);
        space(PT2, [C, D]);
        for frame in [A, B, C, D, E] {
            kern_miri_alloc_pages(frame, 1);
            kern_miri_pool_born(phys(frame, 0), 0x1000, 0x1000);
        }
        kern_miri_alloc_pages(F, 2);
        kern_miri_pool_born(phys(F, 0), 0x2000, 0x1000);
        kern_miri_set_root_page_table(PT);
    }
}

/// Switches to the first address space (`false`) or the second one (`true`).
pub unsafe fn switch_to(second: bool) {
    unsafe { kern_miri_set_root_page_table(if second { PT2 } else { PT }) };
}

/// The kernel returns to user mode: the program takes a step of its script.
pub unsafe fn return_to_user() {
    let mut out = [0usize; 7];
    // No place in the steps is kept: the one user context goes on with them.
    let mut pc = 0;
    unsafe { kern_miri_user_step(0, &mut pc, 0, &mut out) };
}

/// Writes `len` bytes of the pattern `base + i` at `offset` of `frame`.
pub unsafe fn fill(frame: usize, offset: usize, len: usize, base: u8) {
    for i in 0..len {
        unsafe { phys(frame, offset + i).write(base.wrapping_add(i as u8)) };
    }
}
