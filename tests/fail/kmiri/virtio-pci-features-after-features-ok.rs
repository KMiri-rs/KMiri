//@compile-flags: -Zkmiri-toml=dev/test_utils/pci.toml -Zmiri-permissive-provenance
//@error-in-other-file: only after DRIVER and before FEATURES_OK

//! A driver that changes the features it accepted after `FEATURES_OK` gets a
//! report: the device library (rust-vmm `virtio-device`) ignores the write,
//! and so does QEMU.

#[path = "../../../dev/test_utils/pci_util.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        let bar = init_device(SLOT_RNG as usize);
        bar_write(bar, 0x08, 4, 0);
        bar_write(bar, 0x0c, 4, 0);
    }
}
