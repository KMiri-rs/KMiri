// The work argument's protector must reject the handler's conflicting access.
// No IRQ API or yielding call occurs in the loop: timer delivery is asynchronous.
// Expect Stacked Borrows UB in handler, with handler, work, and main on the stack.
//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-timer.toml

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

static mut STATE: u32 = 0;

fn handler() {
    unsafe {
        *core::ptr::addr_of_mut!(STATE) += 1; //~ ERROR: protected
    }
}

fn work(r: &mut u32) {
    for i in 0..1000 {
        *r = i;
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
    work(unsafe { &mut *core::ptr::addr_of_mut!(STATE) });
}
