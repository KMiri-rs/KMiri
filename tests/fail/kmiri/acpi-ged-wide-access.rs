//@compile-flags: -Zkmiri-toml=dev/test_utils/acpi.toml -Zmiri-permissive-provenance

//! The registers of the generic event device are byte registers (see
//! acpi-shutdown); QEMU accepts no wider access, and KMiri reports one.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        prepare_paging();
        at(LINEAR + 0xfea0_0200).cast::<u16>().read_volatile(); //~ ERROR: only 1-byte integer accesses are modelled
    }
}
