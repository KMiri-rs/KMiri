//@compile-flags: -Zkmiri-toml=dev/test_utils/clint.toml -Zmiri-permissive-provenance
//! A masked level interrupt stays raised, as a bit of RISC-V `mip` shows it,
//! but is not taken until it is unmasked, as with a bit of `mie`.

#[path = "../../../dev/test_utils/clint.rs"]
mod clint;
#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicUsize, Ordering};

static ENTRIES: AtomicUsize = AtomicUsize::new(0);

extern "Rust" fn handler(vector: u8) {
    assert_eq!(vector, clint::TIMER);
    clint::set_mtimecmp(0, u64::MAX);
    ENTRIES.fetch_add(1, Ordering::SeqCst);
}

fn main() {
    irq::register_entry(handler);
    clint::no_timer();
    irq::set_source_enabled(clint::TIMER, false);
    assert!(!irq::source_is_pending(clint::TIMER));
    clint::set_mtimecmp(0, 0);
    irq::enable();
    for _ in 0..100 {
        std::hint::black_box(());
    }
    assert_eq!(ENTRIES.load(Ordering::SeqCst), 0);
    assert!(irq::source_is_pending(clint::TIMER));
    irq::set_source_enabled(clint::TIMER, true);
    while ENTRIES.load(Ordering::SeqCst) == 0 {
        std::hint::black_box(());
    }
    assert!(!irq::source_is_pending(clint::TIMER));
}
