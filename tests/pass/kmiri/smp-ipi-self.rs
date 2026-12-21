//@compile-flags: -Zkmiri-toml=dev/test_utils/smp2-no-switch.toml
//! Sending an IPI to the current CPU delivers it on the current CPU.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/smp.rs"]
mod smp;

use std::sync::atomic::{AtomicUsize, Ordering};

static HANDLED_CPU: AtomicUsize = AtomicUsize::new(usize::MAX);

fn handler(kind: u32, _line: u32) {
    assert_eq!(kind, irq::IPI);
    HANDLED_CPU.store(smp::current(), Ordering::Relaxed);
}

fn main() {
    irq::register_entry(handler);
    irq::enable();
    irq::send_ipi(0);
    assert_eq!(HANDLED_CPU.load(Ordering::Relaxed), 0);
}
