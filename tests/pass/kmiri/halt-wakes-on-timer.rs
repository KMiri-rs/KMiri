//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-timer.toml
//! A single halted CPU wakes when its timer expires.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicBool, Ordering};

static TIMER_RAN: AtomicBool = AtomicBool::new(false);

fn handler(kind: u32, _line: u32) {
    assert_eq!(kind, irq::TIMER);
    irq::next_tick();
    TIMER_RAN.store(true, Ordering::Release);
}

fn main() {
    irq::register_entry(handler);
    irq::start_timer();
    irq::halt();
    assert!(TIMER_RAN.load(Ordering::Acquire));
}
