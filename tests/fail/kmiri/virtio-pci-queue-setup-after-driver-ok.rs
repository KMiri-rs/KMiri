//@compile-flags: -Zkmiri-toml=dev/test_utils/pci.toml -Zmiri-permissive-provenance
//@error-in-other-file: only after FEATURES_OK and before DRIVER_OK

//! A driver that moves a queue's descriptor table after `DRIVER_OK` gets a
//! report: the device library (rust-vmm `virtio-device`) takes a queue's
//! setup only between `FEATURES_OK` and `DRIVER_OK`, and ignores it otherwise.

#[path = "../../../dev/test_utils/pci_util.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        let bar = init_device(SLOT_RNG as usize);
        bar_write(bar, 0x20, 4, (DESC + 0x400) as u64);
    }
}
