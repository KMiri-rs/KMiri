//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-timer.toml

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicUsize, Ordering};

static TIMER_RUNS: AtomicUsize = AtomicUsize::new(0);

extern "Rust" fn timer_handler() {
    TIMER_RUNS.fetch_add(1, Ordering::SeqCst);
}

fn entry(kind: u32, _line: u32) {
    assert_eq!(kind, irq::TIMER);
    irq::next_tick();
    timer_handler();
}

fn main() {
    irq::register_entry(entry);
    irq::start_timer();
    // The interrupt that `start_timer` waits for does not count.
    TIMER_RUNS.store(0, Ordering::SeqCst);
    while TIMER_RUNS.load(Ordering::SeqCst) == 0 {
        std::hint::spin_loop();
    }
    assert_eq!(TIMER_RUNS.load(Ordering::SeqCst), 1);
}
