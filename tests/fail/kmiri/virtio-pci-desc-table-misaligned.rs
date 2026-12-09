//@compile-flags: -Zkmiri-toml=dev/test_utils/pci.toml -Zmiri-permissive-provenance
//@error-in-other-file: descriptor table breaks alignment constraints

//! A driver that puts a queue's descriptor table at an address that is not a
//! multiple of 16 (VIRTIO 1.3, section 2.7) gets a report: the device library
//! (rust-vmm `virtio-queue`) refuses the address.

#[path = "../../../dev/test_utils/pci_util.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        paging();
        let command = ecam_read(SLOT_RNG as usize, 4, 2);
        ecam_write(SLOT_RNG as usize, 4, 2, command | 4);
        let bar = bar4(SLOT_RNG as usize);
        bar_write(bar, 0x14, 1, 0);
        bar_write(bar, 0x14, 1, 1 | 2);
        bar_write(bar, 0x08, 4, 1);
        bar_write(bar, 0x0c, 4, 1);
        bar_write(bar, 0x14, 1, 1 | 2 | 8);
        bar_write(bar, 0x16, 2, 0);
        bar_write(bar, 0x20, 4, (DESC + 8) as u64);
    }
}
