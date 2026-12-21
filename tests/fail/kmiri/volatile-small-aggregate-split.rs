//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-net.toml -Zmiri-permissive-provenance

//! A volatile load of `[u8; 6]` from a device is 4 bytes and then 2 on x86-64.
//! The registers of a virtio-mmio device take whole 4-byte accesses only: the
//! first access is one, and the second is reported.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        prepare_paging();
        at(LINEAR + 0x1000_8000).cast::<[u8; 6]>().read_volatile(); //~ ERROR: invalid virtio mmio read
    }
}
