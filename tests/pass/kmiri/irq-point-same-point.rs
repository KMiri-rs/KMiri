//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-point-same-point.toml
// `[[irq.inject]]` entries at one point count its reaches each by itself: one
// that is delivered does not keep the others from counting that reach.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicUsize, Ordering};

/// Which call of `tick` the program is at.
static CALL: AtomicUsize = AtomicUsize::new(0);
/// For vectors 41, 42 and 43, the call of `tick` at which each arrived.
static ARRIVED: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];

extern "Rust" fn entry(vector: u8) {
    ARRIVED[usize::from(vector - 41)].store(CALL.load(Ordering::Relaxed), Ordering::Relaxed);
}

#[inline(never)]
fn tick() {}

fn main() {
    irq::register_entry(entry);
    for call in 1..=4 {
        CALL.store(call, Ordering::Relaxed);
        tick();
    }
    let arrived: Vec<usize> = ARRIVED.iter().map(|call| call.load(Ordering::Relaxed)).collect();
    assert_eq!(arrived, [1, 2, 3]);
}
