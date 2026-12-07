//@compile-flags: -Zkmiri-toml=dev/test_utils/pci.toml -Zmiri-permissive-provenance

//! The MSI-X table and pending bit array take aligned accesses only, as on QEMU.

#[path = "../../../dev/test_utils/pci_util.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        init_device(SLOT_RNG as usize);
        kern_miri_mmio_read(at(LINEAR + 0xfebd_0000 + 2), 4); //~ ERROR: unaligned offset
    }
}
