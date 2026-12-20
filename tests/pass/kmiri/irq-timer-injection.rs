//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-timer.toml -Zmiri-permissive-provenance

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

const TIMER_VECTOR: u8 = 40;

use std::sync::atomic::{AtomicUsize, Ordering};

static TIMER_RUNS: AtomicUsize = AtomicUsize::new(0);

extern "Rust" fn timer_handler() {
    TIMER_RUNS.fetch_add(1, Ordering::SeqCst);
}

extern "Rust" fn entry(vector: u8) {
    assert_eq!(vector, TIMER_VECTOR);
    timer_handler();
}

fn main() {
    irq::register_entry(entry);
    irq::start_timer(TIMER_VECTOR);
    // The interrupt that `start_timer` waits for does not count.
    TIMER_RUNS.store(0, Ordering::SeqCst);
    while TIMER_RUNS.load(Ordering::SeqCst) == 0 {
        std::hint::spin_loop();
    }
    assert_eq!(TIMER_RUNS.load(Ordering::SeqCst), 1);
}
