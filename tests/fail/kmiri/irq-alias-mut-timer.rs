// An asynchronous IRQ invalidates the task's long-lived mutable reference.
// The loop uses no IRQ API or yielding call: only MIR block boundaries trigger ticks.
// A later loop write must fail Stacked Borrows after the handler accesses STATE.
//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-timer.toml

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

static mut STATE: u32 = 0;

fn handler() {
    unsafe {
        *core::ptr::addr_of_mut!(STATE) += 1;
    }
}

fn entry(kind: u32, _line: u32) {
    assert_eq!(kind, irq::TIMER);
    irq::next_tick();
    handler();
}

fn main() {
    irq::register_entry(entry);
    irq::start_timer();
    let r = unsafe { &mut *core::ptr::addr_of_mut!(STATE) };
    for i in 0..1000 {
        *r = i; //~ ERROR: attempting a write access
    }
}
