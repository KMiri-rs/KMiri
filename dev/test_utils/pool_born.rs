//! Shims and a two-page pool for the `pool-born-*` tests, on top of the
//! `physical_copy` fixture: the pool is the block a page allocator handed
//! out at `DST`, reached at `LINEAR + DST`.

#![allow(dead_code)]

pub use super::utils::kern_miri_pool_born;
use super::utils::*;

/// For both size and alignment, when who frees is not told the layout.
pub const LAYOUT_UNKNOWN: usize = usize::MAX;

unsafe extern "Rust" {
    pub fn kern_miri_pool_died(ptr: *mut u8, size: usize);
    pub fn kern_miri_object_born(ptr: *mut u8, size: usize, align: usize) -> *mut u8;
    pub fn kern_miri_object_died(ptr: *mut u8, size: usize, align: usize) -> *mut u8;
    pub fn kern_miri_dealloc_pages(paddr: usize, count: usize);
}

pub const POOL_SIZE: usize = 0x2000;

/// The address `offset` bytes into the pool, as an allocator computes it.
pub fn block(offset: usize) -> *mut u8 {
    at(LINEAR + DST + offset)
}

/// Allocates the two pages at `DST` and announces them as a pool.
pub unsafe fn pool() {
    unsafe {
        prepare_paging();
        kern_miri_alloc_pages(DST, 2);
        kern_miri_pool_born(block(0), POOL_SIZE, 0x1000);
    }
}
