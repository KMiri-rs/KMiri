//@compile-flags: -Zkmiri-toml=dev/test_utils/smp2-no-switch.toml
//! A context switched away inside its handler on one CPU is switched back to
//! on another CPU and returns from the interrupt there: interrupts are then on
//! on that CPU.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/smp.rs"]
mod smp;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

unsafe extern "Rust" {
    fn kern_miri_context_create(
        func: fn(usize),
        arg: usize,
        stack_end: usize,
        stack_size: usize,
    ) -> usize;
    fn kern_miri_context_switch(thread: usize);
}

static A: AtomicUsize = AtomicUsize::new(0);
static OTHER: AtomicUsize = AtomicUsize::new(0);
static A_SWITCHED_AWAY: AtomicBool = AtomicBool::new(false);
static DONE: AtomicBool = AtomicBool::new(false);

fn handler(_kind: u32, _line: u32) {
    assert_eq!(smp::current(), 0);
    unsafe { kern_miri_context_switch(OTHER.load(Ordering::SeqCst)) };
    // Switched back to by CPU 1, still inside the handler.
    assert_eq!(smp::current(), 1);
    assert!(!irq::is_enabled());
}

fn a(_: usize) {
    irq::enable();
    irq::raise();
    std::hint::black_box(());
    // Returned from the interrupt on CPU 1.
    assert_eq!(smp::current(), 1);
    assert!(irq::is_enabled());
    DONE.store(true, Ordering::SeqCst);
}

/// Runs on CPU 0 once A is switched away inside its handler.
fn other(_: usize) {
    A_SWITCHED_AWAY.store(true, Ordering::SeqCst);
    while !DONE.load(Ordering::SeqCst) {
        std::hint::spin_loop();
    }
}

fn cpu1(_: usize) {
    while !A_SWITCHED_AWAY.load(Ordering::SeqCst) {
        std::hint::spin_loop();
    }
    unsafe { kern_miri_context_switch(A.load(Ordering::SeqCst)) };
}

fn main() {
    irq::register_entry(handler);
    unsafe {
        A.store(kern_miri_context_create(a, 0, 0x6000000, 0x100000), Ordering::SeqCst);
        OTHER.store(kern_miri_context_create(other, 0, 0x6200000, 0x100000), Ordering::SeqCst);
    }
    smp::start(1, cpu1, 0);
    unsafe { kern_miri_context_switch(A.load(Ordering::SeqCst)) };
    assert!(DONE.load(Ordering::SeqCst));
}
