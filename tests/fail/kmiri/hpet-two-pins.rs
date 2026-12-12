//@error-in-other-file: while another timer routes to pin 2
//@compile-flags: -Zkmiri-toml=dev/test_utils/hpet.toml -Zmiri-permissive-provenance

//! Two HPET timers (see hpet-timer) with interrupts on different I/O APIC pins
//! at once are not modelled: KMiri gives a device one interrupt line.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/hpet.rs"]
mod hpet;

use hpet::*;

fn main() {
    unsafe { utils::prepare_paging() };
    write(CONFIG, ENABLE);
    write(timer(0).0, TN_ENABLE | route(2));
    write(timer(1).0, TN_ENABLE | route(8));
}
