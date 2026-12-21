//@compile-flags: -Zkmiri-toml=dev/test_utils/no-paging.toml
//! `kern_miri_wait_for_interrupt(false)` with interrupts off: a pending
//! interrupt wakes the CPU, and is taken only once interrupts are turned on.
//! One that is pending already makes the call return at once.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicBool, Ordering};

static RAN: AtomicBool = AtomicBool::new(false);

fn handler(kind: u32, _line: u32) {
    assert_eq!(kind, irq::TIMER);
    irq::stop_timer();
    RAN.store(true, Ordering::SeqCst);
}

fn main() {
    irq::register_entry(handler);
    let deadline = irq::now() + 1_000_000;
    irq::set_timer(deadline);
    irq::wait();
    // Woken by the pending timer interrupt, which was not taken.
    let woken = irq::now();
    assert!((deadline..deadline + 1000).contains(&woken));
    assert!(!irq::is_enabled());
    assert!(!RAN.load(Ordering::SeqCst));
    irq::wait();
    assert!(irq::now() < woken + 1000);
    assert!(!RAN.load(Ordering::SeqCst));
    irq::enable();
    std::hint::black_box(());
    assert!(RAN.load(Ordering::SeqCst));
}
