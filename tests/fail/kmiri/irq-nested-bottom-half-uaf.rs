//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-every-step.toml
// A bottom half that runs with interrupts on, as Asterinas's does, holds a
// pointer across the window in which they are on. A timer interrupt nests
// there and frees what the pointer points to.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

static mut SLOT: *mut u64 = std::ptr::null_mut();

fn handler(kind: u32, _line: u32) {
    match kind {
        // The timer replaces the slot.
        irq::TIMER => unsafe {
            irq::next_tick();
            let old = SLOT;
            SLOT = Box::into_raw(Box::new(2));
            drop(Box::from_raw(old));
        },
        // Another interrupt: its bottom half reads the slot with interrupts on.
        irq::IPI => unsafe {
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
    irq::start_timer();
    irq::raise();
    std::hint::black_box(());
}
