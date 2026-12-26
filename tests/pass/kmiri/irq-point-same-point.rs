//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-point-same-point.toml -Zmiri-permissive-provenance
// `[[irq.inject]]` entries at one point count its reaches each by itself: one
// that is delivered does not keep the others from counting that reach.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/irq_lines.rs"]
mod irq_lines;

use std::sync::atomic::{AtomicUsize, Ordering};

/// Which call of `tick` the program is at.
static CALL: AtomicUsize = AtomicUsize::new(0);
/// For the timer and for lines 7 and 3, the call of `tick` at which each arrived.
static ARRIVED: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];

fn entry(kind: u32, line: u32) {
    let i = match (kind, line) {
        (irq::TIMER, 0) => 0,
        (irq::LINE, 7) => 1,
        (irq::LINE, 3) => 2,
        _ => panic!("unexpected interrupt {kind}, {line}"),
    };
    if kind == irq::TIMER {
        irq::next_tick();
    } else {
        irq_lines::clear(if line == 3 { irq_lines::DEV3 } else { irq_lines::DEV7 });
        irq::ack_line(line);
    }
    ARRIVED[i].store(CALL.load(Ordering::Relaxed), Ordering::Relaxed);
}

#[inline(never)]
fn tick() {}

fn main() {
    irq::register_entry(entry);
    for (device, line) in [(irq_lines::DEV3, 3), (irq_lines::DEV7, 7)] {
        irq_lines::init(device);
        irq::unmask_line(line);
        irq_lines::raise(device);
    }
    irq::start_timer();
    for call in 1..=4 {
        CALL.store(call, Ordering::Relaxed);
        tick();
    }
    let arrived: Vec<usize> = ARRIVED.iter().map(|call| call.load(Ordering::Relaxed)).collect();
    assert_eq!(arrived, [1, 2, 3]);
}
