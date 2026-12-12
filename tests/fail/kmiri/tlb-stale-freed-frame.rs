//@compile-flags: -Zkmiri-toml=dev/test_utils/tlb.toml -Zmiri-permissive-provenance
//@error-in-other-file: access through a stale TLB entry
//! The kernel unmaps a page and frees its frame, but does not flush the TLB:
//! the CPU still reaches the freed frame through the entry it cached.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/tlb_util.rs"]
mod tlb;

use tlb::*;

fn main() {
    unsafe {
        prepare();
        map(0, A | PRESENT | WRITABLE);
        assert_eq!(read(0), 0xa0);
        map(0, 0);
        kern_miri_dealloc_pages(A, 1);
        read(0);
    }
}
