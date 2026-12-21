//@compile-flags: -Zkmiri-toml=dev/test_utils/no-paging.toml
//! The timer of a CPU (`kern_miri_timer_set`) is a level: its interrupt is
//! pending from the deadline on, and the handler is entered again until it
//! moves the deadline past the time (`kern_miri_time_now`). It starts off. A
//! deadline that a later call moves away gives nothing.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicUsize, Ordering};

static ENTRIES: AtomicUsize = AtomicUsize::new(0);

fn handler(kind: u32, line: u32) {
    assert_eq!((kind, line), (irq::TIMER, 0));
    // Leave the level pending twice.
    if ENTRIES.fetch_add(1, Ordering::SeqCst) == 2 {
        irq::stop_timer();
    }
}

fn entries() -> usize {
    ENTRIES.load(Ordering::SeqCst)
}

/// At least 1000 basic blocks.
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
    // A basic block takes a nanosecond (`[clock]` has another rate).
    let now = irq::now();
    assert!((start + 1000..start + 100_000).contains(&now));
    assert_eq!(entries(), 0, "the timer starts off");

    irq::set_timer(irq::now() + 500);
    irq::stop_timer();
    spin();
    assert_eq!(entries(), 0, "canceled");

    let deadline = irq::now() + 500;
    irq::set_timer(deadline);
    assert_eq!(entries(), 0);
    while entries() < 3 {
        std::hint::black_box(());
    }
    assert!(irq::now() >= deadline);
    spin();
    assert_eq!(entries(), 3);

    // A deadline in the past: the interrupt is pending at once.
    ENTRIES.store(2, Ordering::SeqCst);
    irq::set_timer(1);
    std::hint::black_box(());
    assert_eq!(entries(), 3);
}
