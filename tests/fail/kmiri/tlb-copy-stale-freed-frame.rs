//@compile-flags: -Zkmiri-toml=dev/test_utils/tlb.toml -Zmiri-permissive-provenance

//! As `tlb-copy-stops-before-stale`, but the copy can read its source, so it does
//! write through the stale entry.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/tlb_util.rs"]
mod tlb;

use tlb::*;

unsafe extern "Rust" {
    fn kern_miri_copy(dst: *mut u8, src: *const u8, len: usize, fault: *mut [usize; 2]) -> usize;
}

fn main() {
    unsafe {
        prepare();
        map(0, A | PRESENT | WRITABLE);
        write(0, 1);
        map(0, 0);
        kern_miri_dealloc_pages(A, 1);
        map(1, B | PRESENT | WRITABLE);
        let mut fault = [0usize; 2];
        kern_miri_copy(utils::at(U), utils::at(U + PAGE), 1, &mut fault); //~ ERROR: access through a stale TLB entry
    }
}
