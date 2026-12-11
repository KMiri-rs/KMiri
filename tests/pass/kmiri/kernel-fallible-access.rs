//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! The accesses that may page-fault (`kern_miri_*_fallible`) stop at the first
//! byte that the page table does not let them access and describe the fault.
//!
//! A four-level page table maps user page U onto frame A writable, U+0x1000
//! onto frame B read-only, and nothing at U+0x2000.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use std::ptr;

use utils::*;

unsafe extern "Rust" {
    fn kern_miri_copy_fallible(dst: *mut u8, src: *const u8, len: usize, fault: *mut [usize; 2]) -> usize;
    fn kern_miri_fill_fallible(dst: *mut u8, value: u8, len: usize, fault: *mut [usize; 2]) -> usize;
    fn kern_miri_atomic_load_u32_fallible(ptr: *const u32, fault: *mut [usize; 2]) -> u32;
    fn kern_miri_atomic_cmpxchg_u32_fallible(
        ptr: *mut u32,
        old: u32,
        new: u32,
        fault: *mut [usize; 2],
    ) -> u32;
}

const U: usize = 0x4000_0000;
const A: usize = SRC;
const B: usize = DST;
const PRESENT: usize = 1;
const WRITABLE: usize = 2;
// Fault flags: a fault, the page was present, the access wrote.
const FAULT: usize = 1;
const PROTECTION: usize = 2;
const WRITE: usize = 4;

unsafe fn pte(table: usize, index: usize, value: usize) {
    ptr::with_exposed_provenance_mut::<usize>(KERNEL + table + index * 8).write(value);
}

fn main() {
    unsafe {
        // PML4, PDPT, PD and PT, one page each.
        kern_miri_alloc_pages(PT, 4);
        kern_miri_retype_pages(PT, 4, TypedKind::PageTable, 8);
        let (pdpt, pd, pt) = (PT + 0x1000, PT + 0x2000, PT + 0x3000);
        pte(PT, (U >> 39) & 511, pdpt | PRESENT | WRITABLE);
        pte(pdpt, (U >> 30) & 511, pd | PRESENT | WRITABLE);
        pte(pd, (U >> 21) & 511, pt | PRESENT | WRITABLE);
        pte(pt, (U >> 12) & 511, A | PRESENT | WRITABLE);
        pte(pt, ((U >> 12) & 511) + 1, B | PRESENT);
        kern_miri_alloc_pages(A, 1);
        kern_miri_alloc_pages(B, 1);
        let data: Vec<u8> = (0..0x2000).map(|i| (i % 251) as u8).collect();
        kern_miri_write_bytes(A, data.as_ptr(), 0x1000);
        kern_miri_write_bytes(B, data[0x1000..].as_ptr(), 0x1000);
        kern_miri_set_root_page_table(PT);

        let mut fault = [0usize; 2];
        let mut buf = vec![0u8; 0x2000];

        // Reading across the writable and the read-only page does not fault.
        let done = kern_miri_copy_fallible(buf.as_mut_ptr(), at(U + 0xf00), 0x200, &mut fault);
        assert_eq!((done, fault), (0x200, [0, 0]));
        assert_eq!(buf[..0x200], data[0xf00..0x1100]);

        // Reading on into the page that is not mapped stops there.
        let done = kern_miri_copy_fallible(buf.as_mut_ptr(), at(U + 0x1f00), 0x200, &mut fault);
        assert_eq!((done, fault), (0x100, [U + 0x2000, FAULT]));
        assert_eq!(buf[..0x100], data[0x1f00..0x2000]);

        // Writing on into the read-only page stops there; the bytes before are written.
        let src: Vec<u8> = (0..0x100).map(|i| 255 - i as u8).collect();
        let done = kern_miri_copy_fallible(at(U + 0xf80), src.as_ptr(), 0x100, &mut fault);
        assert_eq!((done, fault), (0x80, [U + 0x1000, FAULT | PROTECTION | WRITE]));
        kern_miri_copy_fallible(buf.as_mut_ptr(), at(U + 0xf00), 0x100, &mut fault);
        assert_eq!(buf[..0x80], data[0xf00..0xf80]);
        assert_eq!(buf[0x80..0x100], src[..0x80]);

        // When the read and the write fault at the same byte, the read faults.
        let done = kern_miri_copy_fallible(at(U + 0x1000), at(U + 0x2000), 8, &mut fault);
        assert_eq!((done, fault), (0, [U + 0x2000, FAULT]));

        // A fill stops at the read-only page.
        let done = kern_miri_fill_fallible(at(U + 0xff0), 0xab, 0x20, &mut fault);
        assert_eq!((done, fault), (0x10, [U + 0x1000, FAULT | PROTECTION | WRITE]));
        kern_miri_copy_fallible(buf.as_mut_ptr(), at(U + 0xfe0), 0x30, &mut fault);
        assert_eq!(buf[..0x10], src[0x60..0x70]);
        assert_eq!(buf[0x10..0x20], [0xab; 0x10]);
        assert_eq!(buf[0x20..0x30], data[0x1000..0x1010]);

        // Atomics: a load reads a read-only page; a compare-exchange writes, even
        // when the comparison fails; a page that is not mapped faults.
        let word = u32::from_le_bytes(data[0x1000..0x1004].try_into().unwrap());
        let value = kern_miri_atomic_load_u32_fallible(at(U + 0x1000).cast(), &mut fault);
        assert_eq!((value, fault), (word, [0, 0]));
        kern_miri_atomic_cmpxchg_u32_fallible(at(U + 0x1000).cast(), !word, 0, &mut fault);
        assert_eq!(fault, [U + 0x1000, FAULT | PROTECTION | WRITE]);
        kern_miri_atomic_load_u32_fallible(at(U + 0x2004).cast(), &mut fault);
        assert_eq!(fault, [U + 0x2004, FAULT]);
        let old = kern_miri_atomic_cmpxchg_u32_fallible(at(U + 0xff0).cast(), 0xabab_abab, 7, &mut fault);
        assert_eq!((old, fault), (0xabab_abab, [0, 0]));
        assert_eq!(kern_miri_atomic_load_u32_fallible(at(U + 0xff0).cast(), &mut fault), 7);
    }
}
