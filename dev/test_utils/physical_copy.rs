//! Shared fixture for the `physical-copy` tests: the `kern_miri_*` shims, the
//! test memory-layout constants, and a `prepare_paging` helper that maps a huge
//! region of virtual memory at `LINEAR` onto physical 0, letting each test
//! address physical memory directly as `LINEAR + X`.
//!
//! Test files pull this in with
//! `#[path = "../../dev/test_utils/physical_copy.rs"] mod utils; use utils::*;`.

#![allow(dead_code)]

use std::ptr;

unsafe extern "Rust" {
    pub fn kern_miri_alloc_pages(paddr: usize, count: usize);
    pub fn kern_miri_pool_born(ptr: *mut u8, size: usize, align: usize);
    pub fn kern_miri_copy(dst: *mut u8, src: *const u8, len: usize, fault: *mut [usize; 2]) -> usize;
    pub fn kern_miri_set_root_page_table(paddr: usize);
    pub fn kern_miri_dma_map(daddr: usize, ptr: *mut u8, len: usize, direction: usize);
    pub fn kern_miri_dma_unmap(daddr: usize, len: usize);
}

/// Hands the `len` bytes of physical memory at `paddr` to devices to read
/// and write (`kern_miri_dma_map`), through the linear mapping of
/// `prepare_paging`, as a kernel hands over the memory of its rings and
/// buffers.
pub unsafe fn hand_over(paddr: usize, len: usize) {
    unsafe { kern_miri_dma_map(paddr, at(LINEAR + paddr), len, 2) }
}

/// Zeroes `count` frames from physical address `paddr` on, through the linear
/// mapping of `prepare_paging`.
pub unsafe fn zero_frames(paddr: usize, count: usize) {
    unsafe { fill(at(LINEAR + paddr), 0, count * 0x1000, ptr::null_mut()) };
}

/// Sets `len` bytes at `dst` to `value`, as the `memset` of a kernel does: it copies them,
/// up to a page at a time, from a page of such bytes. Returns the number of bytes set
/// before the page fault that `fault` tells of, if it is given and there is one.
pub unsafe fn fill(dst: *mut u8, value: u8, len: usize, fault: *mut [usize; 2]) -> usize {
    let page = [value; 0x1000];
    let mut done = 0;
    while done < len {
        let n = (len - done).min(page.len());
        let set = unsafe { kern_miri_copy(dst.wrapping_add(done), page.as_ptr(), n, fault) };
        done += set;
        if set < n {
            break;
        }
    }
    done
}

/// Copies `len` bytes at `data` to physical address `paddr`, through the
/// linear mapping.
pub unsafe fn write_frames(paddr: usize, data: *const u8, len: usize) {
    unsafe { kern_miri_copy(at(LINEAR + paddr), data, len, ptr::null_mut()) };
}

/// A load of `size` bytes, as a kernel does it on a device register:
/// `read_volatile` of that width.
pub unsafe fn volatile_read(ptr: *const u8, size: usize) -> u64 {
    unsafe {
        match size {
            1 => ptr.read_volatile().into(),
            2 => ptr.cast::<u16>().read_volatile().into(),
            4 => ptr.cast::<u32>().read_volatile().into(),
            8 => ptr.cast::<u64>().read_volatile(),
            _ => panic!("a register access of {size} bytes"),
        }
    }
}

/// The store of `size` bytes: `write_volatile` of that width.
pub unsafe fn volatile_write(ptr: *mut u8, size: usize, value: u64) {
    unsafe {
        match size {
            1 => ptr.write_volatile(value as u8),
            2 => ptr.cast::<u16>().write_volatile(value as u16),
            4 => ptr.cast::<u32>().write_volatile(value as u32),
            8 => ptr.cast::<u64>().write_volatile(value),
            _ => panic!("a register access of {size} bytes"),
        }
    }
}

// Test memory layout (physical addresses unless noted):
// - SRC / DST: the physical pages used as copy source and destination, placed
//   inside the huge `LINEAR` window so `LINEAR + X` reaches them.
// - LINEAR: the base of a canonical upper-half virtual region. `prepare_paging`
//   maps it onto physical 0, so `LINEAR + X` addresses physical `X` (the copy
//   source/destination are touched this way).
// - KERNEL: the kernel direct-map base: physical address `P` is accessed at
//   `KERNEL + P`. The test reads/writes the page table itself through it.
// - PT: the physical address of one page set aside for the page table.
// Not every test uses every constant (e.g. `overlap-*` only uses `SRC`), so
// silence the dead-code lint on the shared fixture.

pub const SRC: usize = 0x0400_0000;
pub const DST: usize = 0x0401_0000;
pub const LINEAR: usize = 0xffff_8000_0000_0000;
pub const KERNEL: usize = 0xffff_ffff_8000_0000;
pub const PT: usize = 0x0500_0000;

/// The virtual address `vaddr` as a pointer, the way a kernel passes an address
/// it computed (e.g. of a frame in its linear mapping) to `kern_miri_copy`.
pub fn at(vaddr: usize) -> *mut u8 {
    ptr::with_exposed_provenance_mut(vaddr)
}

// Build a minimal x86-64-style page table so that `LINEAR + X` resolves to
// physical `X`. A single present + huge (PS) PML4 entry for `LINEAR`'s index
// maps a 512 GiB region starting at `LINEAR` onto physical 0, covering the
// whole test physical memory.
//
// Steps:
// 1. `PT` receives one page, which becomes a block of its own
//    (`kern_miri_pool_born`): the PML4 is written through the kernel direct
//    map as typed memory.
// 2. `root` is the PML4 entry for `LINEAR`'s PML4 index — (LINEAR >> 39) & 511
//    == 256 — i.e. byte 256 * 8 of the page, accessed via the direct map.
// 3. `root.write(0x81)` installs PML4[256] = present (bit 0) | huge-page (bit 7,
//    "PS") with physical base 0.
// 4. `kern_miri_set_root_page_table(PT)` makes it the active PML4.
//
// Net effect: `LINEAR + X` accesses physical `X`; SRC (64 MiB) and DST
// (64 MiB + 64 KiB) both lie inside that window.
pub unsafe fn prepare_paging() {
    kern_miri_alloc_pages(PT, 1);
    kern_miri_pool_born(at(KERNEL + PT), 0x1000, 0x1000);
    let root = ptr::with_exposed_provenance_mut::<usize>(KERNEL + PT + ((LINEAR >> 39) & 511) * 8);
    root.write(0x81);
    kern_miri_set_root_page_table(PT);
}
