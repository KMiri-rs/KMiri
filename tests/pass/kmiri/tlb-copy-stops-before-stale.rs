//@compile-flags: -Zkmiri-toml=dev/test_utils/tlb.toml -Zmiri-permissive-provenance
//! A copy that may fault stops at the first byte that it cannot read, and does
//! not reach what it would have written there: a TLB entry of that page, stale
//! and of a frame that was freed, is not used.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/tlb_util.rs"]
mod tlb;

use tlb::*;
use utils::{at, kern_miri_alloc_pages, write_frames};

unsafe extern "Rust" {
    fn kern_miri_copy(dst: *mut u8, src: *const u8, len: usize, fault: *mut [usize; 2]) -> usize;
}

/// One more frame.
const C: usize = B + PAGE;

fn main() {
    unsafe {
        prepare();
        map(0, A | PRESENT | WRITABLE);
        write(0, 1);
        map(0, 0);
        kern_miri_dealloc_pages(A, 1);
        // Page 1 is not mapped.
        let mut fault = [0usize; 2];
        let done = kern_miri_copy(at(U), at(U + PAGE), 1, &mut fault);
        assert_eq!((done, fault), (0, [U + PAGE, 1]));
        // Copies of 16 bytes over a page boundary. The source faults at its second
        // page, where the destination would come to a stale one, page 5.
        map(4, B | PRESENT | WRITABLE);
        map(8, B | PRESENT | WRITABLE);
        kern_miri_alloc_pages(C, 1);
        write_frames(C, [0u8; 0x1000].as_ptr(), 0x1000);
        map(5, C | PRESENT | WRITABLE);
        write(5, 1);
        map(5, 0);
        kern_miri_dealloc_pages(C, 1);
        let (stale, missing) = (U + 5 * PAGE - 8, U + 9 * PAGE - 8);
        let done = kern_miri_copy(at(stale), at(missing), 16, &mut fault);
        assert_eq!((done, fault), (8, [U + 9 * PAGE, 1]));
        // The destination faults at once, before the source comes to it.
        let done = kern_miri_copy(at(U + 9 * PAGE), at(stale), 16, &mut fault);
        assert_eq!((done, fault), (0, [U + 9 * PAGE, 5]));
        kern_miri_tlb_flush_all(true);
    }
}
