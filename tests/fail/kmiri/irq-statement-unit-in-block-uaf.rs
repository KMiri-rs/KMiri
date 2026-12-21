//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-every-step.toml
// An interrupt between loading a pointer and using it, inside one basic block:
// the handler frees what the pointer points to. With `unit = "statement"` and
// an interrupt after every step, one falls in this window, which an interrupt
// at the start of every block misses
// (pass/kmiri/irq-every-block-misses-in-block-window.rs).

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

static mut SLOT: *mut u64 = std::ptr::null_mut();

fn entry(_kind: u32, _line: u32) {
    irq::next_tick();
    unsafe {
        let old = SLOT;
        SLOT = Box::into_raw(Box::new(2));
        drop(Box::from_raw(old));
    }
}

#[inline(never)]
fn read_slot() -> u64 {
    unsafe {
        let p = SLOT;
        *p //~ ERROR: has been freed
    }
}

fn main() {
    unsafe { SLOT = Box::into_raw(Box::new(1)) };
    irq::register_entry(entry);
    irq::start_timer();
    for _ in 0..20 {
        assert!(read_slot() >= 1);
    }
}
