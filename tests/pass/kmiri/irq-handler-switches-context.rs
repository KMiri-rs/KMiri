//@compile-flags: -Zkmiri-toml=dev/test_utils/smp2-no-switch.toml
//! A handler that switches to another kernel context, as a kernel that preempts
//! on interrupt return does. The CPU then runs that context, which takes an
//! interrupt of its own, and the interrupted context finishes its handler when
//! it is switched back to.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicUsize, Ordering};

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
static B: AtomicUsize = AtomicUsize::new(0);
static STEP: AtomicUsize = AtomicUsize::new(0);

fn step(from: usize) {
    assert_eq!(STEP.compare_exchange(from, from + 1, Ordering::SeqCst, Ordering::SeqCst), Ok(from));
}

fn handler(kind: u32, _line: u32) {
    match kind {
        irq::IPI => {
            // On A.
            step(1);
            unsafe { kern_miri_context_switch(B.load(Ordering::SeqCst)) };
            // A again, still inside this handler.
            step(4);
        }
        irq::TIMER => {
            // On B.
            irq::stop_timer();
            step(2);
        }
        _ => unreachable!(),
    }
}

fn a(_: usize) {
    irq::enable();
    step(0);
    irq::raise();
    std::hint::black_box(());
    step(5);
}

fn b(_: usize) {
    // A is inside its handler, but this CPU now runs B, which is not.
    irq::enable();
    irq::set_timer(0);
    std::hint::black_box(());
    step(3);
    unsafe { kern_miri_context_switch(A.load(Ordering::SeqCst)) };
    step(6);
}

fn main() {
    irq::register_entry(handler);
    unsafe {
        A.store(kern_miri_context_create(a, 0, 0x7000000, 0x100000), Ordering::SeqCst);
        B.store(kern_miri_context_create(b, 0, 0x7200000, 0x100000), Ordering::SeqCst);
        kern_miri_context_switch(A.load(Ordering::SeqCst));
        // A returned; B is still where it switched to A.
        kern_miri_context_switch(B.load(Ordering::SeqCst));
    }
    assert_eq!(STEP.load(Ordering::SeqCst), 7);
}
