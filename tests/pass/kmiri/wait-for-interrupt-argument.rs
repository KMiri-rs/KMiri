//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-timer.toml -Zmiri-permissive-provenance
//! `kern_miri_wait_for_interrupt(enable_irq)` stops the CPU until an interrupt
//! is pending. With `true` it turns interrupts on first, in one step (x86
//! `sti; hlt`), and the interrupt is taken. With `false` interrupts stay as
//! they are: here they are on (x86 `hlt`), so the interrupt is taken too. With
//! them off an x86 CPU is not woken (`fail/kmiri/wait-for-interrupt-cli-hlt.rs`),
//! a RISC-V one is (`wait-for-interrupt-keeps-flag.rs`).

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicUsize, Ordering};

unsafe extern "Rust" {
    fn kern_miri_wait_for_interrupt(enable_irq: bool);
    fn kern_miri_irq_is_enabled() -> bool;
}

static TICKS: AtomicUsize = AtomicUsize::new(0);

extern "Rust" fn handler(vector: u8) {
    assert_eq!(vector, 32);
    TICKS.fetch_add(1, Ordering::SeqCst);
}

fn ticks() -> usize {
    TICKS.load(Ordering::SeqCst)
}

fn main() {
    irq::register_entry(handler);
    irq::start_timer(32);

    irq::disable();
    let before = ticks();
    unsafe { kern_miri_wait_for_interrupt(true) };
    assert!(unsafe { kern_miri_irq_is_enabled() });
    assert!(ticks() > before);

    let before = ticks();
    unsafe { kern_miri_wait_for_interrupt(false) };
    assert!(unsafe { kern_miri_irq_is_enabled() });
    assert!(ticks() > before);
}
