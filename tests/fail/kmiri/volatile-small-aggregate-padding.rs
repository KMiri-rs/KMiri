//@compile-flags: -Zkmiri-toml=dev/test_utils/pci.toml -Zmiri-permissive-provenance

//! A volatile store to a device of a struct with padding: natively the device
//! sees whatever the padding byte holds, which KMiri cannot give it; it reports
//! that, and not undefined behavior.

#[path = "../../../dev/test_utils/pci_util.rs"]
mod utils;

use utils::*;

#[derive(Clone, Copy)]
#[repr(C)]
struct Padded {
    low: u8,
    high: u16,
}

fn main() {
    unsafe {
        let bar = init_device(SLOT_BLK as usize);
        at(LINEAR + bar + COMMON).cast::<Padded>().write_volatile(Padded { low: 1, high: 0 }); //~ ERROR: uninitialized bytes
    }
}
