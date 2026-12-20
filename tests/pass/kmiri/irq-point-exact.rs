//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-point-exact.toml -Zmiri-permissive-provenance
// An `[[irq.inject]]` entry with `exact` names one function: a closure of
// that function, whose name starts with the function's, is not it.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

static IN_CLOSURE: AtomicBool = AtomicBool::new(false);
/// 1: the interrupt arrived outside the closure; 2: inside it.
static FIRED: AtomicUsize = AtomicUsize::new(0);

extern "Rust" fn entry(_vector: u8) {
    FIRED.store(if IN_CLOSURE.load(Ordering::Relaxed) { 2 } else { 1 }, Ordering::Relaxed);
}

#[inline(never)]
fn step() {}

#[inline(never)]
fn outer() {
    let closure = || {
        IN_CLOSURE.store(true, Ordering::Relaxed);
        step();
        step();
        IN_CLOSURE.store(false, Ordering::Relaxed);
    };
    closure();
    step();
}

fn main() {
    irq::register_entry(entry);
    irq::start_timer(40);
    outer();
    assert_eq!(FIRED.load(Ordering::Relaxed), 1);
}
