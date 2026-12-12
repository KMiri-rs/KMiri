//@compile-flags: -Zkmiri-toml=dev/test_utils/pit-hpet.toml -Zmiri-permissive-provenance

//! The PIT and the HPET share pin 2 of the I/O APIC. While the HPET has
//! legacy replacement routing on, its timer 0 has the pin and the PIT's
//! channel 0 asserts nothing, as on QEMU; when the routing is off again, the
//! PIT's interrupts come back.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/pit.rs"]
mod pit;
#[path = "../../../dev/test_utils/hpet.rs"]
mod hpet;
#[path = "../../../dev/test_utils/ioapic_route.rs"]
mod ioapic_route;

use std::sync::atomic::{AtomicUsize, Ordering};

use hpet::*;
use ioapic_route::ioapic_route;
use pit::*;
use utils::*;

const VECTOR: u8 = 0x30;
static RUNS: AtomicUsize = AtomicUsize::new(0);

extern "Rust" fn entry(vector: u8) {
    assert_eq!(vector, VECTOR);
    RUNS.fetch_add(1, Ordering::SeqCst);
}

fn main() {
    unsafe { prepare_paging() };
    irq::register_entry(entry);
    ioapic_route(2, VECTOR);

    // The PIT at 1000 Hz: a period is 999 847 ns.
    program(0, 2, 1193);
    irq::halt();
    assert_eq!(RUNS.load(Ordering::SeqCst), 1);

    // The HPET takes the pin: the next interrupt is that of its timer 0, 5 ms
    // (500 000 ticks of 10 ns) from now, although five periods of the PIT
    // pass before.
    write(CONFIG, ENABLE | LEGACY);
    let start = tsc();
    let (config, comparator) = timer(0);
    write(comparator, read(COUNTER) + 500_000);
    write(config, TN_ENABLE);
    irq::halt();
    assert_eq!(RUNS.load(Ordering::SeqCst), 2);
    assert!(tsc() - start >= 5_000_000);
    write(config, 0);

    // The PIT has the pin again.
    write(CONFIG, ENABLE);
    let start = tsc();
    irq::halt();
    assert_eq!(RUNS.load(Ordering::SeqCst), 3);
    assert!(tsc() - start < 1_000_000);
}
