//@error-in-other-file: delivery mode 6
//@compile-flags: -Zkmiri-toml=dev/test_utils/lapic.toml -Zmiri-permissive-provenance

//! A start-up IPI through the local APIC (see lapic-ipi) is not modelled: a
//! kernel starts KMiri's other CPUs with `kern_miri_start_cpu`.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/lapic.rs"]
mod lapic;

use lapic::*;

fn main() {
    unsafe { utils::prepare_paging() };
    write(ICR_HIGH, 1 << 24);
    write(ICR_LOW, 6 << 8 | 0x08);
}
