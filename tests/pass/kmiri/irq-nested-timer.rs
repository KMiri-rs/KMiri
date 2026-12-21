//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-every-step.toml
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

fn handler(kind: u32, _line: u32) {
    match kind {
        irq::TIMER => {
            irq::next_tick();
            TICKS.fetch_add(1, Ordering::SeqCst);
        }
        irq::IPI => {
            let before = TICKS.load(Ordering::SeqCst);
            spin();
            assert_eq!(TICKS.load(Ordering::SeqCst), before);
            irq::enable();
            for _ in 0..8 {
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
    irq::start_timer();
    irq::raise();
    std::hint::black_box(());
}
