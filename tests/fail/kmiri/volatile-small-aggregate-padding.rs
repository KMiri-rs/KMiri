//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-net.toml -Zmiri-permissive-provenance

//! A volatile store to a device of a struct with padding: natively the device
//! sees whatever the padding byte holds, which KMiri cannot give it; it reports
//! that, and not undefined behavior.

#[path = "../../../dev/test_utils/physical_copy.rs"]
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
        prepare_paging();
        // The register that selects the word of the device features.
        at(LINEAR + 0x1000_8014).cast::<Padded>().write_volatile(Padded { low: 1, high: 0 }); //~ ERROR: uninitialized bytes
    }
}
