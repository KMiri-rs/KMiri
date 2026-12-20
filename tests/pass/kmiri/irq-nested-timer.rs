//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-every-step.toml -Zmiri-permissive-provenance
//! A timer tick while a handler runs with interrupts off is dropped; once the
//! handler turns interrupts on, ticks arrive in it as nested interrupts.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicUsize, Ordering};

static TICKS: AtomicUsize = AtomicUsize::new(0);

#[inline(never)]
fn spin() {
    for i in 0..16 {
        std::hint::black_box(i);
    }
}

extern "Rust" fn handler(vector: u8) {
    match vector {
        40 => {
            TICKS.fetch_add(1, Ordering::SeqCst);
        }
        50 => {
            let before = TICKS.load(Ordering::SeqCst);
            spin();
            assert_eq!(TICKS.load(Ordering::SeqCst), before);
            // A return from a nested handler leaves interrupts off except on
            // x86, so turn them on again each time.
            for _ in 0..8 {
                irq::enable();
                spin();
            }
            irq::disable();
            assert!(TICKS.load(Ordering::SeqCst) >= before + 8);
        }
        _ => unreachable!(),
    }
}

fn main() {
    irq::register_entry(handler);
    irq::start_timer(40);
    irq::raise(50);
    std::hint::black_box(());
}
