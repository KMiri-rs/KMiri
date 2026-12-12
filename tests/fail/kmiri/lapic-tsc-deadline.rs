//@error-in-other-file: the TSC-deadline timer mode is not modelled
//@compile-flags: -Zkmiri-toml=dev/test_utils/lapic.toml -Zmiri-permissive-provenance

//! The TSC-deadline mode of the local APIC timer (see lapic-timer) is not
//! modelled, and KMiri's CPUID does not offer it: selecting it is reported.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/lapic.rs"]
mod lapic;

use lapic::*;

fn main() {
    unsafe { utils::prepare_paging() };
    write(SVR, 0xff | SVR_ENABLE);
    write(LVT_TIMER, 0x40 | 1 << 18);
}
