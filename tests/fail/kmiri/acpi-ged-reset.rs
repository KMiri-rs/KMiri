//@compile-flags: -Zkmiri-toml=dev/test_utils/acpi.toml -Zmiri-permissive-provenance

//! The reset register of the generic event device (see acpi-shutdown) would
//! restart the machine, which KMiri cannot do: writing the reset value to it
//! is reported. KMiri's FADT does not offer the register.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

unsafe extern "Rust" {
    fn kern_miri_mmio_write(ptr: *mut u8, size: usize, value: u64);
}

fn main() {
    unsafe {
        prepare_paging();
        kern_miri_mmio_write(at(LINEAR + 0xfea0_0202), 1, 0x42); //~ ERROR: KMiri cannot restart the machine
    }
}
