//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-timer.toml
//! The periodic injection counter of `[irq]` (`tick_interval_basic_blocks`)
//! makes the timer of the CPU expire early: time jumps to its deadline, so the
//! interrupt is pending as it is when that time comes by itself. A timer that
//! is off gives nothing.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicU64, Ordering};

/// A span of time that takes as many basic blocks to pass by itself, more than
/// a test runs.
const FAR: u64 = 1 << 40;
static ENTRIES: AtomicU64 = AtomicU64::new(0);

fn handler(kind: u32, _line: u32) {
    assert_eq!(kind, irq::TIMER);
    ENTRIES.fetch_add(1, Ordering::SeqCst);
    // The next deadline, as the tick handler of a kernel sets it.
    irq::set_timer(irq::now() + FAR);
}

fn entries() -> u64 {
    ENTRIES.load(Ordering::SeqCst)
}

/// Several intervals of the counter.
fn spin() {
    for _ in 0..1000 {
        std::hint::black_box(());
    }
}

fn main() {
    irq::register_entry(handler);
    irq::enable();
    let start = irq::now();
    spin();
    assert_eq!(entries(), 0, "the timer is off");
    assert!(irq::now() - start < FAR);

    irq::set_timer(start + FAR);
    while entries() < 4 {
        std::hint::black_box(());
    }
    let elapsed = irq::now() - start;
    assert!((4 * FAR..5 * FAR).contains(&elapsed), "time went on to each deadline");
}
