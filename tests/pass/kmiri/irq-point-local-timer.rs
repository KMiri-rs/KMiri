//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-point-local-timer.toml -Zmiri-permissive-provenance

//! An `[[irq.inject]]` entry without a vector makes the CPU's local timer
//! expire at its point, here the timer of the local APIC: time moves on to
//! when the count reaches zero, and the vector of the timer entry is
//! delivered at the point, once. While the timer does not run the point is
//! passed.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/lapic.rs"]
mod lapic;

use std::hint::spin_loop;
use std::sync::atomic::{AtomicUsize, Ordering};

use lapic::*;

const VECTOR: u8 = 0x40;
const SECOND: u32 = 1_000_000_000;
static RUNS: AtomicUsize = AtomicUsize::new(0);
static STEPS: AtomicUsize = AtomicUsize::new(0);
/// The steps taken when the interrupt arrived.
static STEPS_THEN: AtomicUsize = AtomicUsize::new(0);

extern "Rust" fn entry(vector: u8) {
    assert_eq!(vector, VECTOR);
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
    unsafe { utils::prepare_paging() };
    irq::register_entry(entry);
    write(LVT_TIMER, VECTOR.into());
    write(DIVIDE, DIVIDE_BY_1);

    // The timer does not run.
    outer();
    assert_eq!(RUNS.load(Ordering::SeqCst), 0);

    // One-shot, a second from now: it expires between the two steps.
    write(INITIAL_COUNT, SECOND);
    outer();
    assert_eq!(RUNS.load(Ordering::SeqCst), 1);
    assert_eq!(STEPS_THEN.load(Ordering::SeqCst), 3);
    assert_eq!(read(CURRENT_COUNT), 0, "time went on to when the timer expired");
    for _ in 0..100 {
        spin_loop();
    }
    assert_eq!(RUNS.load(Ordering::SeqCst), 1, "delivered once");
}
