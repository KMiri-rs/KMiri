//@error-in-other-file: uses a level-triggered interrupt
//@compile-flags: -Zkmiri-toml=dev/test_utils/hpet.toml -Zmiri-permissive-provenance

//! A level-triggered timer interrupt of the HPET (see hpet-timer) is not
//! modelled: the I/O APIC of KMiri only takes edge-triggered interrupts.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/hpet.rs"]
mod hpet;

use hpet::*;

fn main() {
    unsafe { utils::prepare_paging() };
    write(CONFIG, ENABLE);
    write(timer(0).0, TN_ENABLE | 1 << 1 | route(2));
}
