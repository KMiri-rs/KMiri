//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-timer.toml
//! `kern_miri_wait_for_interrupt(enable_irq)` stops the CPU until an interrupt
//! is pending. With `true` it turns interrupts on first, in one step, and the
//! interrupt is taken before it returns. With `false` interrupts stay as they
//! are: here they are on, so the interrupt is taken too
//! (`wait-for-interrupt-keeps-flag.rs` has them off).

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicUsize, Ordering};

static TICKS: AtomicUsize = AtomicUsize::new(0);

fn handler(kind: u32, _line: u32) {
    assert_eq!(kind, irq::TIMER);
    irq::next_tick();
    TICKS.fetch_add(1, Ordering::SeqCst);
}

fn ticks() -> usize {
    TICKS.load(Ordering::SeqCst)
}

fn main() {
    irq::register_entry(handler);
    irq::start_timer();

    irq::disable();
    let before = ticks();
    irq::halt();
    assert!(ticks() > before);
    assert!(irq::is_enabled());

    let before = ticks();
    irq::wait();
    assert!(ticks() > before);
    assert!(irq::is_enabled());
}
