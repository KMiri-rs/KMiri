//@compile-flags: -Zkmiri-toml=dev/test_utils/pci.toml -Zmiri-permissive-provenance
//@error-in-other-file: queue reset

//! A driver that accepted `VIRTIO_F_RING_RESET` and resets a queue gets a
//! report: KMiri does not model the queue reset register.

#[path = "../../../dev/test_utils/pci_util.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        let bar = init_device_accepting(SLOT_RNG as usize, 1 << 32 | 1 << 40);
        bar_write(bar, 0x3a, 2, 1);
    }
}
