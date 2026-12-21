//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-net.toml -Zmiri-permissive-provenance

//! A register of a device read with a plain load through a reference to the
//! device's registers (see device-window-reference): a compiler may drop or
//! repeat such a load, and KMiri models device registers only for volatile
//! accesses.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

/// The first register of a virtio-mmio device.
#[repr(C)]
struct Registers {
    magic: u32,
}

fn main() {
    unsafe { prepare_paging() };
    let registers: &'static Registers = unsafe { &*at(LINEAR + 0x1000_8000).cast() };
    let _magic = registers.magic; //~ ERROR: a non-volatile read of 4 bytes
}
