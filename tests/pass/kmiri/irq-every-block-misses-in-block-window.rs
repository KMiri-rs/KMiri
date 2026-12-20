//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-every-block.toml -Zmiri-permissive-provenance
// The window of fail/kmiri/irq-statement-unit-in-block-uaf.rs with an
// interrupt at the start of every basic block: none falls inside the window,
// which lies within one block.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicUsize, Ordering};

static mut SLOT: *mut u64 = std::ptr::null_mut();
static HANDLED: AtomicUsize = AtomicUsize::new(0);

extern "Rust" fn entry(_vector: u8) {
    unsafe {
        let old = SLOT;
        SLOT = Box::into_raw(Box::new(2));
        drop(Box::from_raw(old));
    }
    HANDLED.fetch_add(1, Ordering::Relaxed);
}

#[inline(never)]
fn read_slot() -> u64 {
    unsafe {
        let p = SLOT;
        *p
    }
}

fn main() {
    unsafe { SLOT = Box::into_raw(Box::new(1)) };
    irq::register_entry(entry);
    irq::start_timer(40);
    for _ in 0..20 {
        assert!(read_slot() >= 1);
    }
    irq::disable();
    assert!(HANDLED.load(Ordering::Relaxed) > 20);
    unsafe { drop(Box::from_raw(SLOT)) };
}
