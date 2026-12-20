//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-point-eligible.toml -Zmiri-permissive-provenance
// An `[[irq.inject]]` entry counts only the times its point is reached with
// interrupts enabled.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicUsize, Ordering};

static CALLS: AtomicUsize = AtomicUsize::new(0);
static FIRED_AT: AtomicUsize = AtomicUsize::new(usize::MAX);

extern "Rust" fn entry(_vector: u8) {
    FIRED_AT.store(CALLS.load(Ordering::Relaxed), Ordering::Relaxed);
}

#[inline(never)]
fn eligible_probe() {
    CALLS.fetch_add(1, Ordering::Relaxed);
}

fn main() {
    irq::register_entry(entry);
    irq::start_timer(40);
    irq::disable();
    eligible_probe(); // call 0: not counted
    irq::enable();
    eligible_probe(); // call 1: the first eligible reach
    eligible_probe(); // call 2: the second, the interrupt arrives before it counts
    eligible_probe();
    assert_eq!(FIRED_AT.load(Ordering::Relaxed), 2);
}
