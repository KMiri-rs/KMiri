//@compile-flags: -Zkmiri-toml=dev/test_utils/acpi.toml -Zmiri-permissive-provenance

//! The registers of the generic event device are byte registers (see
//! acpi-shutdown); QEMU accepts no wider access, and KMiri reports one.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

unsafe extern "Rust" {
    fn kern_miri_mmio_read(ptr: *const u8, size: usize) -> u64;
}

fn main() {
    unsafe {
        prepare_paging();
        kern_miri_mmio_read(at(LINEAR + 0xfea0_0200), 2); //~ ERROR: only 1-byte integer accesses are modelled
    }
}
