//@compile-flags: -Zkmiri-toml=dev/test_utils/smp2-irq-lines.toml -Zmiri-permissive-provenance
//! The line of a device interrupts CPU 0, also while that has interrupts off
//! and another CPU waits for an interrupt. Any CPU can acknowledge it.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/irq_lines.rs"]
mod lines;
#[path = "../../../dev/test_utils/smp.rs"]
mod smp;

use std::hint::spin_loop;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use lines::*;

/// The interrupts of the line.
static ENTRIES: AtomicUsize = AtomicUsize::new(0);
/// CPU 1 acknowledged the first one.
static ACKED: AtomicBool = AtomicBool::new(false);

fn handler(kind: u32, line: u32) {
    assert_eq!((kind, line, smp::current()), (irq::LINE, 3, 0));
    clear(DEV3);
    ENTRIES.fetch_add(1, Ordering::SeqCst);
}

fn cpu1(_: usize) {
    irq::enable();
    while ENTRIES.load(Ordering::SeqCst) == 0 {
        spin_loop();
    }
    // The handler on CPU 0 left the acknowledgement to this CPU.
    irq::ack_line(3);
    ACKED.store(true, Ordering::SeqCst);
    // The second interrupt is pending for CPU 0 only.
    while ENTRIES.load(Ordering::SeqCst) == 1 {
        spin_loop();
    }
}

fn main() {
    irq::register_entry(handler);
    irq::enable();
    init(DEV3);
    irq::unmask_line(3);
    smp::start(1, cpu1, 0);

    raise(DEV3);
    while !ACKED.load(Ordering::SeqCst) {
        spin_loop();
    }

    irq::disable();
    raise(DEV3);
    for _ in 0..100 {
        spin_loop();
    }
    assert_eq!(ENTRIES.load(Ordering::SeqCst), 1);
    irq::enable();
    std::hint::black_box(());
    assert_eq!(ENTRIES.load(Ordering::SeqCst), 2);
}
