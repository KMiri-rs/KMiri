//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance
//! A page-table entry without the present bit maps nothing, whatever its other
//! bits: here bit 7, which makes a present entry of a higher level a huge page.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/tlb_util.rs"]
mod tlb;

use tlb::*;

const BIT_7: usize = 1 << 7;

fn main() {
    unsafe {
        let page = std::ptr::with_exposed_provenance::<u8>(U);
        prepare();
        map(0, A | PRESENT | BIT_7);
        assert_eq!(page.read_volatile(), 0xa0);
        map(0, A | BIT_7);
        page.read_volatile(); //~ ERROR: neither memory that the kernel has nor a device
    }
}
