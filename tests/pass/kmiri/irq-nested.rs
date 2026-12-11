//@compile-flags: -Zkmiri-toml=dev/test_utils/smp2-irq.toml
//! A handler that turns interrupts on can be interrupted, as a kernel's bottom
//! half that runs with interrupts on is: the second interrupt nests, its
//! handler runs to the end, and then the first handler goes on. A handler that
//! leaves interrupts off takes none: what is raised meanwhile waits for it to
//! return.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicUsize, Ordering};

unsafe extern "Rust" {
    fn kern_miri_irq_is_enabled() -> bool;
}

static STEP: AtomicUsize = AtomicUsize::new(0);

fn step(from: usize) {
    assert_eq!(STEP.compare_exchange(from, from + 1, Ordering::SeqCst, Ordering::SeqCst), Ok(from));
}

fn enabled() -> bool {
    unsafe { kern_miri_irq_is_enabled() }
}

extern "Rust" fn handler(vector: u8) {
    match vector {
        40 => {
            step(1);
            irq::enable();
            irq::raise(41);
            std::hint::black_box(());
            step(3);
            // x86 `iret` restores the flag the nested interrupt found;
            // elsewhere it stays as the nested handler left it.
            assert_eq!(enabled(), cfg!(any(target_arch = "x86", target_arch = "x86_64")));
            irq::disable();
        }
        41 => {
            assert!(!enabled());
            step(2);
        }
        42 => {
            step(5);
            irq::raise(43);
            std::hint::black_box(());
            step(6);
        }
        43 => step(7),
        _ => unreachable!(),
    }
}

fn main() {
    irq::register_entry(handler);
    irq::enable();
    step(0);
    irq::raise(40);
    std::hint::black_box(());
    step(4);
    irq::enable();
    irq::raise(42);
    std::hint::black_box(());
    step(8);
}
