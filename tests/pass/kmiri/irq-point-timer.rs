//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-point-timer.toml
//! An `[[irq.inject]]` entry without a source makes the timer of the CPU expire
//! at its point: time moves on to the deadline, and the interrupt is delivered
//! at the point, once. While the timer is off the point is passed.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicUsize, Ordering};

static RUNS: AtomicUsize = AtomicUsize::new(0);
static STEPS: AtomicUsize = AtomicUsize::new(0);
/// The steps taken when the interrupt arrived.
static STEPS_THEN: AtomicUsize = AtomicUsize::new(0);

fn entry(kind: u32, _line: u32) {
    assert_eq!(kind, irq::TIMER);
    irq::stop_timer();
    RUNS.fetch_add(1, Ordering::SeqCst);
    STEPS_THEN.store(STEPS.load(Ordering::SeqCst), Ordering::SeqCst);
}

#[inline(never)]
fn step() {
    STEPS.fetch_add(1, Ordering::SeqCst);
}

#[inline(never)]
fn outer() {
    step();
    step();
}

fn main() {
    irq::register_entry(entry);
    irq::enable();

    // The timer is off.
    outer();
    assert_eq!(RUNS.load(Ordering::SeqCst), 0);

    // A second from now: it expires between the two steps.
    let deadline = irq::now() + 1_000_000_000;
    irq::set_timer(deadline);
    outer();
    assert_eq!(RUNS.load(Ordering::SeqCst), 1);
    assert_eq!(STEPS_THEN.load(Ordering::SeqCst), 3);
    assert!(irq::now() >= deadline, "time went on to when the timer expired");
    outer();
    assert_eq!(RUNS.load(Ordering::SeqCst), 1, "delivered once");
}
