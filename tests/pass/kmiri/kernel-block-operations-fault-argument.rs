//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! The four block operations take where to describe a page fault as their
//! last argument: `kern_miri_copy`, `kern_miri_fill`,
//! `kern_miri_atomic_load_u32` and `kern_miri_atomic_cmpxchg_u32`. With it
//! they stop at the first byte that the page table does not let them access,
//! as an instruction with an exception-table entry does. With a null pointer
//! there they are the kernel's own `memcpy`, `memset` and atomics, which do
//! not fault.
//!
//! A four-level page table maps user page U onto frame A writable, U+0x1000
//! onto frame B read-only, and nothing at U+0x2000.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use std::ptr;

use utils::{
    DST, KERNEL, PT, SRC, TypedKind, at, kern_miri_alloc_pages, kern_miri_retype_pages,
    kern_miri_set_root_page_table, kern_miri_write_bytes,
};

// The fixture declares the earlier form of `kern_miri_copy`, without `fault`.
#[allow(clashing_extern_declarations)]
unsafe extern "Rust" {
    fn kern_miri_copy(dst: *mut u8, src: *const u8, len: usize, fault: *mut [usize; 2]) -> usize;
    fn kern_miri_fill(dst: *mut u8, value: u8, len: usize, fault: *mut [usize; 2]) -> usize;
    fn kern_miri_atomic_load_u32(ptr: *const u32, fault: *mut [usize; 2]) -> u32;
    fn kern_miri_atomic_cmpxchg_u32(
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
        let null = ptr::null_mut();
        let mut buf = vec![0u8; 0x2000];

        // A copy that may fault stops at the page that is not mapped.
        let done = kern_miri_copy(buf.as_mut_ptr(), at(U + 0x1f00), 0x200, &mut fault);
        assert_eq!((done, fault), (0x100, [U + 0x2000, FAULT]));
        assert_eq!(buf[..0x100], data[0x1f00..0x2000]);
        // One that does not fault copies all of it.
        let done = kern_miri_copy(buf.as_mut_ptr(), at(U + 0xf00), 0x200, null);
        assert_eq!(done, 0x200);
        assert_eq!(buf[..0x200], data[0xf00..0x1100]);

        // A fill that may fault stops at the read-only page.
        let done = kern_miri_fill(at(U + 0xff0), 0xab, 0x20, &mut fault);
        assert_eq!((done, fault), (0x10, [U + 0x1000, FAULT | PROTECTION | WRITE]));
        // One that does not fault fills all of it.
        let done = kern_miri_fill(at(U + 0x100), 0x5a, 0x40, null);
        assert_eq!(done, 0x40);
        kern_miri_copy(buf.as_mut_ptr(), at(U + 0xf0), 0x60, null);
        assert_eq!(buf[..0x10], data[0xf0..0x100]);
        assert_eq!(buf[0x10..0x50], [0x5a; 0x40]);
        assert_eq!(buf[0x50..0x60], data[0x140..0x150]);

        // Atomics: a compare-exchange writes, so it faults on the read-only
        // page; a load reads it.
        let word = u32::from_le_bytes(data[0x1000..0x1004].try_into().unwrap());
        let value = kern_miri_atomic_load_u32(at(U + 0x1000).cast(), &mut fault);
        assert_eq!((value, fault), (word, [0, 0]));
        assert_eq!(kern_miri_atomic_load_u32(at(U + 0x1000).cast(), null), word);
        kern_miri_atomic_cmpxchg_u32(at(U + 0x1000).cast(), !word, 0, &mut fault);
        assert_eq!(fault, [U + 0x1000, FAULT | PROTECTION | WRITE]);
        let old = kern_miri_atomic_cmpxchg_u32(at(U + 0xff0).cast(), 0xabab_abab, 7, null);
        assert_eq!(old, 0xabab_abab);
        assert_eq!(kern_miri_atomic_load_u32(at(U + 0xff0).cast(), null), 7);
    }
}
