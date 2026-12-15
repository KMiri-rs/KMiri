//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-timer-1000.toml
//! When every CPU is halted, the machine's time (the TSC on x86) moves on to
//! the next periodic tick of `[irq]` before the tick fires, as a CPU halted in
//! `hlt` sleeps until its timer interrupts while the TSC keeps counting. The
//! tick keeps its period of `tick_interval_basic_blocks` (1000, much longer
//! than a round of the loops below) ticks of time across halts, so a program
//! that waits for a time sees as many ticks as that time holds.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::arch::x86_64::_rdtsc;
use std::sync::atomic::{AtomicU64, Ordering};

const INTERVAL: u64 = 1000;

static TICKS: AtomicU64 = AtomicU64::new(0);
static LAST_TICK_TSC: AtomicU64 = AtomicU64::new(0);

extern "Rust" fn handler(vector: u8) {
    if vector == 32 {
        LAST_TICK_TSC.store(unsafe { _rdtsc() }, Ordering::Relaxed);
        TICKS.fetch_add(1, Ordering::Relaxed);
    }
}

fn main() {
    irq::register_entry(handler);
    irq::set_timer_vector(32);

    // Each halt sleeps until the next tick, one period after the one before.
    irq::halt();
    let mut last = LAST_TICK_TSC.load(Ordering::Relaxed);
    for _ in 0..4 {
        irq::halt();
        let now = LAST_TICK_TSC.load(Ordering::Relaxed);
        assert_eq!(now - last, INTERVAL);
        last = now;
    }

    // Waiting for 100 periods by halting takes 100 ticks.
    let start = unsafe { _rdtsc() };
    let ticks = TICKS.load(Ordering::Relaxed);
    while unsafe { _rdtsc() } - start < 100 * INTERVAL {
        irq::halt();
    }
    let waited = TICKS.load(Ordering::Relaxed) - ticks;
    assert!((100..=101).contains(&waited), "{waited} ticks");
}
