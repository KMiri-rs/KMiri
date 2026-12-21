//@compile-flags: -Zkmiri-toml=dev/test_utils/no-paging.toml
//! Halting with a pending IRQ enables IF and returns immediately so the IRQ is delivered.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicBool, Ordering};

static HANDLED: AtomicBool = AtomicBool::new(false);

fn handler(kind: u32, _line: u32) {
    assert_eq!(kind, irq::IPI);
    HANDLED.store(true, Ordering::Release);
}

fn main() {
    irq::register_entry(handler);
    irq::disable();
    irq::raise();
    irq::halt();
    assert!(HANDLED.load(Ordering::Acquire));
}
