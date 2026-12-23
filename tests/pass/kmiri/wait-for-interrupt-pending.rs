//@compile-flags: -Zkmiri-toml=dev/test_utils/no-paging.toml
//! `kern_miri_wait_for_interrupt(true)` turns interrupts on and waits in one step: an
//! interrupt that is pending already ends the wait, and is taken. A kernel that found nothing
//! to do with interrupts off waits this way, so that it does not miss the interrupt that
//! arrives meanwhile. In two steps it would (`fail/kmiri/wait-for-interrupt-two-steps.rs`).

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

static TAKEN: AtomicUsize = AtomicUsize::new(0);

fn handler(kind: u32, _line: u32) {
    assert_eq!(kind, irq::IPI);
    TAKEN.fetch_add(1, Relaxed);
}

fn main() {
    irq::register_entry(handler);
    irq::disable();
    // The only interrupt there will be.
    irq::raise();
    assert_eq!(TAKEN.load(Relaxed), 0);
    irq::halt();
    assert_eq!(TAKEN.load(Relaxed), 1);
    assert!(irq::is_enabled());
}
