//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-every-step.toml -Zmiri-permissive-provenance
// A bottom half that runs with interrupts on, as Asterinas's does, holds a
// pointer across the window in which they are on. A timer interrupt nests
// there and frees what the pointer points to.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

static mut SLOT: *mut u64 = std::ptr::null_mut();

extern "Rust" fn handler(vector: u8) {
    match vector {
        // The timer replaces the slot.
        40 => unsafe {
            let old = SLOT;
            SLOT = Box::into_raw(Box::new(2));
            drop(Box::from_raw(old));
        },
        // A device interrupt: its bottom half reads the slot with interrupts on.
        50 => unsafe {
            let p = SLOT;
            irq::enable();
            let value = *p; //~ ERROR: has been freed
            irq::disable();
            assert!(value >= 1);
        },
        _ => unreachable!(),
    }
}

fn main() {
    unsafe { SLOT = Box::into_raw(Box::new(1)) };
    irq::register_entry(handler);
    irq::start_timer(40);
    irq::raise(50);
    std::hint::black_box(());
}
