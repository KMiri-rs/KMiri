//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-lines.toml -Zmiri-permissive-provenance
//! A handler that acknowledges the line but leaves the interrupt status of the
//! device as it is: the line is still active, so the interrupt comes again
//! after every return, and the interrupted code goes on only once a handler
//! deals with the device. The PLIC specification ("Interrupt Gateways") and the
//! level-triggered lines of an x86 IOAPIC behave so; QEMU's RISC-V PLIC does
//! not.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/irq_lines.rs"]
mod lines;

use std::sync::atomic::{AtomicUsize, Ordering};

use lines::*;

static ENTRIES: AtomicUsize = AtomicUsize::new(0);

fn handler(kind: u32, line: u32) {
    assert_eq!((kind, line), (irq::LINE, 3));
    if ENTRIES.fetch_add(1, Ordering::SeqCst) == 99 {
        clear(DEV3);
    }
    irq::ack_line(3);
}

fn main() {
    irq::register_entry(handler);
    irq::enable();
    init(DEV3);
    irq::unmask_line(3);
    // One event of the device, 100 interrupts before the next statement.
    raise(DEV3);
    assert_eq!(ENTRIES.load(Ordering::SeqCst), 100);
    for _ in 0..10 {
        std::hint::black_box(());
    }
    assert_eq!(ENTRIES.load(Ordering::SeqCst), 100);
}
