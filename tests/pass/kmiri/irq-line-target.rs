//@compile-flags: -Zkmiri-toml=dev/test_utils/smp2-irq-lines.toml -Zmiri-permissive-provenance
//! The line of a device interrupts one CPU, its target: CPU 0 until
//! `kern_miri_irq_line_set_target` gives another. A line that is pending for a
//! CPU with interrupts off moves with its target. Any CPU can acknowledge it.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/irq_lines.rs"]
mod lines;
#[path = "../../../dev/test_utils/smp.rs"]
mod smp;

use std::hint::spin_loop;
use std::sync::atomic::{AtomicUsize, Ordering};

use lines::*;

/// The interrupts each CPU took.
static ENTRIES: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];

fn handler(kind: u32, line: u32) {
    assert_eq!((kind, line), (irq::LINE, 3));
    clear(DEV3);
    if smp::current() == 0 {
        irq::ack_line(3);
    }
    ENTRIES[smp::current()].fetch_add(1, Ordering::SeqCst);
}

fn cpu1(_: usize) {
    // Sleeps between its interrupts.
    while ENTRIES[1].load(Ordering::SeqCst) < 2 {
        irq::halt();
    }
}

fn wait_for(cpu: usize, entries: usize) {
    while ENTRIES[cpu].load(Ordering::SeqCst) < entries {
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
    wait_for(0, 1);

    irq::set_line_target(3, 1);
    raise(DEV3);
    wait_for(1, 1);
    // The handler on CPU 1 left the acknowledgement to this CPU.
    irq::ack_line(3);

    irq::set_line_target(3, 0);
    irq::disable();
    raise(DEV3);
    for _ in 0..10 {
        spin_loop();
    }
    irq::set_line_target(3, 1);
    wait_for(1, 2);
    irq::enable();
    std::hint::black_box(());
    assert_eq!(ENTRIES[0].load(Ordering::SeqCst), 1);
}
