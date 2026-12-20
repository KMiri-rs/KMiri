//@compile-flags: -Zkmiri-toml=dev/test_utils/pci.toml -Zmiri-permissive-provenance
//@error-in-other-file: x86 compatibility format

//! An MSI-X message that is not the x86 compatibility format KMiri's local
//! APICs take (here, one with the address of the remappable format) is
//! reported, not delivered somewhere.

#[path = "../../../dev/test_utils/pci_util.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        let slot = SLOT_RNG as usize;
        let bar = init_device(slot);
        let table = 0xfebd_0000;
        let write = |offset: usize, value: u32| {
            at(LINEAR + table + offset).cast::<u32>().write_volatile(value.into())
        };
        bar_write(bar, 0x1a, 2, 1);
        write(16, 0xfee0_0010);
        write(24, 0x41);
        write(28, 0);
        ecam_write(slot, 0x98 + 2, 2, 1 << 15);
        kern_miri_alloc_pages(DST, 1);
        hand_over(DST, 0x1000);
        rng_request(bar, DST, 16);
    }
}
