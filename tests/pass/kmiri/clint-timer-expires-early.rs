//@compile-flags: -Zkmiri-toml=dev/test_utils/clint-irq-tick.toml -Zmiri-permissive-provenance
//! The periodic injection counter of `[irq]` (`tick_interval_basic_blocks`)
//! makes the CLINT timer of the CPU expire early: `mtime` jumps to the CPU's
//! `mtimecmp`, so the timer interrupt is pending as it is when that time
//! comes by itself. A `mtimecmp` of all ones is no deadline and gives
//! nothing, and neither does a masked timer interrupt. Before the CPU has
//! taken a timer interrupt the counter leaves the timer alone.

#[path = "../../../dev/test_utils/clint.rs"]
mod clint;
#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::hint::spin_loop;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A span of `mtime` that takes as many basic blocks to pass by itself, more
/// than a test runs.
const FAR: u64 = 1 << 40;
static ENTRIES: AtomicUsize = AtomicUsize::new(0);

extern "Rust" fn handler(vector: u8) {
    assert_eq!(vector, clint::TIMER);
    ENTRIES.fetch_add(1, Ordering::SeqCst);
    // The next deadline, as the tick handler of a kernel sets it.
    clint::set_mtimecmp(0, clint::mtime() + FAR);
}

fn entries() -> usize {
    ENTRIES.load(Ordering::SeqCst)
}

/// Several intervals of the counter.
fn spin() {
    for _ in 0..1000 {
        spin_loop();
    }
}

fn main() {
    irq::register_entry(handler);
    clint::no_timer();
    irq::enable();

    // No deadline.
    let start = clint::mtime();
    spin();
    assert_eq!(entries(), 0);
    assert!(clint::mtime() - start < FAR);

    // No timer interrupt yet: a far deadline is left alone.
    clint::set_mtimecmp(0, start + FAR);
    spin();
    assert_eq!(entries(), 0);
    assert!(clint::mtime() - start < FAR, "time did not jump");

    // A deadline that comes by itself; the handler sets the next ones.
    clint::set_mtimecmp(0, clint::mtime() + 2000);
    while entries() < 4 {
        spin_loop();
    }
    assert!(clint::mtime() >= start + 3 * FAR, "time went on to each deadline");

    // Masked.
    irq::set_source_enabled(clint::TIMER, false);
    let (before, then) = (entries(), clint::mtime());
    spin();
    assert_eq!(entries(), before);
    assert!(clint::mtime() - then < FAR, "time did not jump");
}
