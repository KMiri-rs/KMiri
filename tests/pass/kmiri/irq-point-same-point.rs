//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-point-same-point.toml
// `[[irq.inject]]` entries at one point count its reaches each by itself: one
// that is delivered does not keep the others from counting that reach.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicUsize, Ordering};

/// Which call of `tick` the program is at.
static CALL: AtomicUsize = AtomicUsize::new(0);
/// For the timer and for lines 5 and 6, the call of `tick` at which each arrived.
static ARRIVED: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];

fn entry(kind: u32, line: u32) {
    let i = match (kind, line) {
        (irq::TIMER, 0) => 0,
        (irq::LINE, 5) => 1,
        (irq::LINE, 6) => 2,
        _ => panic!("unexpected interrupt {kind}, {line}"),
    };
    if kind == irq::TIMER {
        irq::next_tick();
    }
    ARRIVED[i].store(CALL.load(Ordering::Relaxed), Ordering::Relaxed);
}

#[inline(never)]
fn tick() {}

fn main() {
    irq::register_entry(entry);
    irq::unmask_line(5);
    irq::unmask_line(6);
    irq::start_timer();
    for call in 1..=4 {
        CALL.store(call, Ordering::Relaxed);
        tick();
    }
    let arrived: Vec<usize> = ARRIVED.iter().map(|call| call.load(Ordering::Relaxed)).collect();
    assert_eq!(arrived, [1, 2, 3]);
}
