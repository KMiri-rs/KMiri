//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! A fallible copy through user mappings goes page by page, as the MMU does:
//! the user pages U and U+0x1000 are frames A and B, which do not follow each
//! other in physical memory and are each a pool of the page allocator (one
//! allocation per frame, as a kernel's port layer announces them). A copy of
//! the user range across both pages reaches each frame's allocation for its
//! own part.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use std::ptr;

use utils::*;

unsafe extern "Rust" {
    fn kern_miri_copy_fallible(dst: *mut u8, src: *const u8, len: usize, fault: *mut [usize; 2]) -> usize;
    fn kern_miri_pool_born(ptr: *mut u8, size: usize, align: usize);
}

const U: usize = 0x4000_0000;
// B lies below A in physical memory.
const A: usize = DST;
const B: usize = SRC;
const USER_RW: usize = 1 | 2 | 4;

unsafe fn pte(table: usize, index: usize, value: usize) {
    ptr::with_exposed_provenance_mut::<usize>(KERNEL + table + index * 8).write(value);
}

fn main() {
    unsafe {
        kern_miri_alloc_pages(PT, 4);
        kern_miri_retype_pages(PT, 4, TypedKind::PageTable, 8);
        let (pdpt, pd, pt) = (PT + 0x1000, PT + 0x2000, PT + 0x3000);
        pte(PT, (U >> 39) & 511, pdpt | USER_RW);
        pte(pdpt, (U >> 30) & 511, pd | USER_RW);
        pte(pd, (U >> 21) & 511, pt | USER_RW);
        pte(pt, (U >> 12) & 511, A | USER_RW);
        pte(pt, ((U >> 12) & 511) + 1, B | USER_RW);
        for frame in [A, B] {
            kern_miri_alloc_pages(frame, 1);
            kern_miri_pool_born(at(KERNEL + frame), 0x1000, 0x1000);
        }
        kern_miri_set_root_page_table(PT);

        let mut fault = [0usize; 2];
        let data: Vec<u8> = (0..0x1400).map(|i| (i % 251) as u8).collect();
        // Kernel to user, across the page boundary: 0x400 bytes into A, the rest into B.
        let done = kern_miri_copy_fallible(at(U + 0xc00), data.as_ptr(), 0x1400, &mut fault);
        assert_eq!((done, fault), (0x1400, [0, 0]));
        // Each frame holds its own part, as seen through the linear mapping.
        assert_eq!(std::slice::from_raw_parts(at(KERNEL + A + 0xc00), 0x400), &data[..0x400]);
        assert_eq!(std::slice::from_raw_parts(at(KERNEL + B), 0x1000), &data[0x400..]);
        // User to kernel, back.
        let mut buf = vec![0u8; 0x1400];
        let done = kern_miri_copy_fallible(buf.as_mut_ptr(), at(U + 0xc00), 0x1400, &mut fault);
        assert_eq!((done, fault), (0x1400, [0, 0]));
        assert_eq!(buf, data);
    }
}
