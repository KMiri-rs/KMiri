//@compile-flags: -Zkmiri-toml=dev/test_utils/no-paging.toml
//! A handler that turns interrupts on can be interrupted, as a kernel's bottom
//! half that runs with interrupts on is: the second interrupt nests, its
//! handler runs to the end, and then the first handler goes on. A handler that
//! leaves interrupts off takes none: what is raised meanwhile waits for it to
//! return.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicUsize, Ordering};

static STEP: AtomicUsize = AtomicUsize::new(0);

fn step(from: usize) {
    assert_eq!(STEP.compare_exchange(from, from + 1, Ordering::SeqCst, Ordering::SeqCst), Ok(from));
}

fn handler(kind: u32, _line: u32) {
    assert!(!irq::is_enabled());
    match (kind, STEP.load(Ordering::SeqCst)) {
        (irq::IPI, 1) => {
            step(1);
            irq::enable();
            irq::set_timer(0);
            std::hint::black_box(());
            step(3);
            // The return from the nested handler turned interrupts on.
            assert!(irq::is_enabled());
            irq::disable();
        }
        (irq::TIMER, 2) => {
            irq::stop_timer();
            step(2);
        }
        (irq::IPI, 5) => {
            step(5);
            irq::set_timer(0);
            std::hint::black_box(());
            step(6);
        }
        (irq::TIMER, 7) => {
            irq::stop_timer();
            step(7);
        }
        other => panic!("unexpected interrupt {other:?}"),
    }
}

fn main() {
    irq::register_entry(handler);
    irq::enable();
    step(0);
    irq::raise();
    std::hint::black_box(());
    step(4);
    assert!(irq::is_enabled());
    irq::raise();
    std::hint::black_box(());
    step(8);
}
