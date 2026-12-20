//@compile-flags: -Zkmiri-toml=dev/test_utils/acpi.toml -Zmiri-permissive-provenance

//! The reset register of the generic event device (see acpi-shutdown) would
//! restart the machine, which KMiri cannot do: writing the reset value to it
//! is reported. KMiri's FADT does not offer the register.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        prepare_paging();
        at(LINEAR + 0xfea0_0202).write_volatile(0x42); //~ ERROR: KMiri cannot restart the machine
    }
}
