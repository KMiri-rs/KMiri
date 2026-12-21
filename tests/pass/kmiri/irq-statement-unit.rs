//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-statement-unit.toml
// With `unit = "statement"`, the injection counters count statements and
// terminators, so interrupts also arrive in the middle of basic blocks; random
// ones are of the sources in `random_sources`. The interrupted code computes
// the same result as with interrupts disabled.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicUsize, Ordering};

static SEEN: [AtomicUsize; 3] = [AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0)];

fn entry(kind: u32, line: u32) {
    let i = match (kind, line) {
        (irq::TIMER, 0) => {
            irq::next_tick();
            0
        }
        (irq::LINE, 5) => 1,
        (irq::LINE, 6) => 2,
        _ => panic!("unexpected interrupt {kind}, {line}"),
    };
    if kind == irq::LINE {
        irq::ack_line(line);
    }
    SEEN[i].fetch_add(1, Ordering::Relaxed);
}

fn mix(mut x: u64, i: u64) -> u64 {
    x ^= i;
    x = x.rotate_left(5);
    x ^= x >> 3;
    x
}

fn main() {
    irq::register_entry(entry);
    irq::unmask_line(5);
    irq::unmask_line(6);
    irq::start_timer();
    let mut x = 0u64;
    let mut i = 0u64;
    while SEEN.iter().any(|s| s.load(Ordering::Relaxed) == 0) {
        x = mix(x, i);
        i += 1;
    }
    irq::disable();
    let mut y = 0u64;
    for j in 0..i {
        y = mix(y, j);
    }
    assert_eq!(x, y);
}
