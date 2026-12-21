//@compile-flags: -Zkmiri-toml=dev/test_utils/no-paging.toml
//! When every CPU waits for an interrupt, time jumps to the earliest deadline
//! of a timer instead of running a billion basic blocks. A kernel that waits
//! for a time by halting between its ticks sees as many ticks as that time
//! holds.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicU64, Ordering};

const PERIOD: u64 = 1_000_000_000;

static TICKS: AtomicU64 = AtomicU64::new(0);
/// When the timer expires next.
static DEADLINE: AtomicU64 = AtomicU64::new(0);

fn handler(kind: u32, _line: u32) {
    assert_eq!(kind, irq::TIMER);
    let deadline = DEADLINE.load(Ordering::Relaxed);
    assert!((deadline..deadline + 1000).contains(&irq::now()));
    TICKS.fetch_add(1, Ordering::Relaxed);
    DEADLINE.store(deadline + PERIOD, Ordering::Relaxed);
    irq::set_timer(deadline + PERIOD);
}

fn main() {
    irq::register_entry(handler);
    let start = irq::now();
    DEADLINE.store(start + PERIOD, Ordering::Relaxed);
    irq::set_timer(start + PERIOD);
    while irq::now() - start < 100 * PERIOD {
        irq::halt();
    }
    assert_eq!(TICKS.load(Ordering::Relaxed), 100);
}
