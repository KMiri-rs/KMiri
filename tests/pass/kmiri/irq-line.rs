//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-lines.toml -Zmiri-permissive-provenance
//! The interrupt line of a device:
//!
//! - It starts masked. An active line that is unmasked interrupts at once.
//! - It is active while the interrupt status of the device is not 0. If the
//!   driver clears that before the CPU took the interrupt, none comes.
//! - Once delivered it is in service, and does not come again until
//!   `kern_miri_irq_line_ack`; if the line is still active then, it does.
//! - Masking it holds back the delivery only: an acknowledgement still counts,
//!   and the line comes when it is unmasked.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/irq_lines.rs"]
mod lines;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use lines::*;

static ENTRIES: AtomicUsize = AtomicUsize::new(0);
/// The handler deals with the device before it returns.
static CLEAR: AtomicBool = AtomicBool::new(true);

fn handler(kind: u32, line: u32) {
    assert_eq!((kind, line), (irq::LINE, 3));
    ENTRIES.fetch_add(1, Ordering::SeqCst);
    if CLEAR.load(Ordering::SeqCst) {
        clear(DEV3);
        irq::ack_line(3);
    }
}

#[track_caller]
fn entries(expected: usize) {
    for _ in 0..10 {
        std::hint::black_box(());
    }
    assert_eq!(ENTRIES.load(Ordering::SeqCst), expected);
}

fn main() {
    irq::register_entry(handler);
    irq::enable();
    init(DEV3);
    raise(DEV3);
    entries(0);
    irq::unmask_line(3);
    entries(1);
    raise(DEV3);
    entries(2);

    // Cleared before the CPU took it.
    irq::disable();
    raise(DEV3);
    clear(DEV3);
    irq::enable();
    entries(2);

    // In service, and active all along.
    CLEAR.store(false, Ordering::SeqCst);
    raise(DEV3);
    entries(3);
    raise(DEV3);
    entries(3);
    irq::ack_line(3);
    entries(4);
    // Dealt with before the acknowledgement: nothing more comes. An
    // acknowledgement of a line that is not in service does nothing.
    clear(DEV3);
    irq::ack_line(3);
    irq::ack_line(3);
    entries(4);

    // Masked while it is in service.
    raise(DEV3);
    entries(5);
    irq::mask_line(3);
    irq::ack_line(3);
    entries(5);
    CLEAR.store(true, Ordering::SeqCst);
    irq::unmask_line(3);
    entries(6);
}
