//@compile-flags: -Zkmiri-toml=dev/test_utils/pci.toml -Zmiri-permissive-provenance

//! The MSI-X table and pending bit array take aligned accesses only, as on QEMU.

#[path = "../../../dev/test_utils/pci_util.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        init_device(SLOT_RNG as usize);
        at(LINEAR + 0xfebd_0000 + 2).cast::<u32>().read_volatile(); //~ ERROR: unaligned offset
    }
}
