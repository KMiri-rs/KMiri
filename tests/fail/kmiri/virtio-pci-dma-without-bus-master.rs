//@compile-flags: -Zkmiri-toml=dev/test_utils/pci.toml -Zmiri-permissive-provenance
//@error-in-other-file: bus master

//! A device that uses DMA while the bus master bit of its command register is
//! clear would have its accesses dropped on real hardware; KMiri does not
//! model that and reports it.

#[path = "../../../dev/test_utils/pci_util.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        let bar = init_device(SLOT_RNG as usize);
        let command = ecam_read(SLOT_RNG as usize, 4, 2);
        ecam_write(SLOT_RNG as usize, 4, 2, command & !4);
        kern_miri_alloc_pages(DST, 1);
        rng_request(bar, DST, 32);
    }
}
