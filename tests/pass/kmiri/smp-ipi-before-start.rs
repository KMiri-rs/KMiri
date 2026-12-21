//@compile-flags: -Zkmiri-toml=dev/test_utils/smp2-no-switch.toml
//! An IPI to a CPU that has not started yet waits: the CPU takes it once it has
//! started and turns its interrupts on.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/smp.rs"]
mod smp;

use std::sync::atomic::{AtomicUsize, Ordering};

static ENTRIES: AtomicUsize = AtomicUsize::new(0);
static DONE: AtomicUsize = AtomicUsize::new(0);

fn handler(kind: u32, _line: u32) {
    assert_eq!(kind, irq::IPI);
    assert_eq!(smp::current(), 1);
    ENTRIES.fetch_add(1, Ordering::SeqCst);
}

fn cpu1(_: usize) {
    assert!(!irq::is_enabled(), "a CPU starts with interrupts off");
    assert_eq!(ENTRIES.load(Ordering::SeqCst), 0);
    irq::enable();
    std::hint::black_box(());
    assert_eq!(ENTRIES.load(Ordering::SeqCst), 1);
    DONE.store(1, Ordering::SeqCst);
}

fn main() {
    irq::register_entry(handler);
    irq::send_ipi(1);
    smp::start(1, cpu1, 0);
    while DONE.load(Ordering::SeqCst) == 0 {
        std::hint::spin_loop();
    }
}
