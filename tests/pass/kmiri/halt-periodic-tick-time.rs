//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-lapic.toml -Zmiri-permissive-provenance
//! When every CPU is halted, the machine's time (the TSC on x86) moves on to
//! the next expiry of a local APIC timer before the timer fires, as a CPU
//! halted in `hlt` sleeps until its timer interrupts while the TSC keeps
//! counting. The timer of `irq::start_timer` is periodic, so each halt wakes
//! one period after the one before, and a program that waits for a time by
//! halting sees as many ticks as that time holds.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::arch::x86_64::_rdtsc;
use std::sync::atomic::{AtomicU64, Ordering};

// `irq::start_timer` counts 10^9, a count a nanosecond (a TSC tick); a
// periodic count of N repeats every N + 1 counts, as in QEMU.
const PERIOD: u64 = 1_000_000_001;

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
    irq::start_timer(32);

    // Each halt sleeps until the next expiry, one period after the one before.
    irq::halt();
    let mut last = LAST_TICK_TSC.load(Ordering::Relaxed);
    for _ in 0..4 {
        irq::halt();
        let now = LAST_TICK_TSC.load(Ordering::Relaxed);
        assert_eq!(now - last, PERIOD);
        last = now;
    }

    // Waiting for 100 periods by halting takes 100 ticks.
    let start = unsafe { _rdtsc() };
    let ticks = TICKS.load(Ordering::Relaxed);
    while unsafe { _rdtsc() } - start < 100 * PERIOD {
        irq::halt();
    }
    let waited = TICKS.load(Ordering::Relaxed) - ticks;
    assert!((100..=101).contains(&waited), "{waited} ticks");
}
