//@compile-flags: -Zkmiri-toml=dev/test_utils/pci.toml -Zmiri-permissive-provenance

//! A volatile load of `[u8; 6]` from a device is 4 bytes and then 2 on x86-64.
//! At offset 2 of virtio-pci's device region the 4 bytes are not aligned,
//! which virtio-pci reports: the first access is 4 bytes, not 1 or 6.

#[path = "../../../dev/test_utils/pci_util.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        let bar = init_device(SLOT_BLK as usize);
        at(LINEAR + bar + DEVICE_CFG + 2).cast::<[u8; 6]>().read_volatile(); //~ ERROR: unaligned offset
    }
}
