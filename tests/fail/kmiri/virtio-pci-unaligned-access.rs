//@compile-flags: -Zkmiri-toml=dev/test_utils/pci.toml -Zmiri-permissive-provenance
//@error-in-other-file: unaligned offset

//! QEMU's virtio-pci regions do not accept an access that is not aligned to its
//! size: it fails on the bus. KMiri does not model that, and reports it.

#[path = "../../../dev/test_utils/pci_util.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        let bar = init_device(SLOT_RNG as usize);
        bar_read(bar, 0x1, 2);
    }
}
