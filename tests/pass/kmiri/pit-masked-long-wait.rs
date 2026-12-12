//@compile-flags: -Zkmiri-toml=dev/test_utils/pit-hpet.toml -Zmiri-permissive-provenance

//! The PIT runs from the start with its pin of the I/O APIC masked: its
//! changes wake no CPU. A CPU that halts for an interrupt that is a long time
//! away (ten seconds, on a timer of the HPET) still gets it: time moves on
//! past the PIT's changes, and the halt is not taken for one that nothing
//! ends.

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
use pit::tsc;
use utils::*;

const VECTOR: u8 = 0x31;
static RUNS: AtomicUsize = AtomicUsize::new(0);

extern "Rust" fn entry(vector: u8) {
    assert_eq!(vector, VECTOR);
    RUNS.fetch_add(1, Ordering::SeqCst);
}

fn main() {
    unsafe { prepare_paging() };
    irq::register_entry(entry);
    // Timer 0 of the HPET on pin 20; pin 2, the PIT's, stays masked.
    ioapic_route(20, VECTOR);
    write(CONFIG, ENABLE);
    let (config, comparator) = timer(0);
    // Ten seconds: 1 000 000 000 ticks of 10 ns.
    write(comparator, read(COUNTER) + 1_000_000_000);
    write(config, TN_ENABLE | route(20));
    let start = tsc();
    irq::halt();
    assert_eq!(RUNS.load(Ordering::SeqCst), 1);
    assert!(tsc() - start >= 10_000_000_000);
}
