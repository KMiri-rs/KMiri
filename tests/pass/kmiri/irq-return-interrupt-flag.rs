//@compile-flags: -Zkmiri-toml=dev/test_utils/no-paging.toml
//! Taking an interrupt turns interrupts off, and returning from the handler
//! turns them on again, on every target and whatever the handler left.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicBool, Ordering};

static RAN: AtomicBool = AtomicBool::new(false);

fn handler(_kind: u32, _line: u32) {
    // Interrupts are off inside the handler, and it leaves them off.
    assert!(!irq::is_enabled());
    RAN.store(true, Ordering::SeqCst);
}

fn main() {
    // A CPU starts with interrupts off.
    assert!(!irq::is_enabled());
    irq::register_entry(handler);
    irq::enable();
    irq::raise();
    std::hint::black_box(());
    assert!(RAN.load(Ordering::SeqCst));
    assert!(irq::is_enabled());
}
