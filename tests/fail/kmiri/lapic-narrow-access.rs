//@compile-flags: -Zkmiri-toml=dev/test_utils/lapic.toml -Zmiri-permissive-provenance

//! The registers of the local APIC (see lapic-timer) are 32 bits wide; an
//! access of another width is reported.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/lapic.rs"]
mod lapic;

use lapic::*;
use utils::*;

fn main() {
    unsafe {
        prepare_paging();
        kern_miri_mmio_read(at(LINEAR + LAPIC + ID), 1); //~ ERROR: only 4-byte integer accesses to a register are modelled
    }
}
