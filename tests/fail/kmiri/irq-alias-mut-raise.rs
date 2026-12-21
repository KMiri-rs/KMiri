// Explicit delivery deterministically invalidates the task's mutable reference.
// Unlike the timer loops, this case intentionally calls the IRQ API to fix the timing.
// The interrupt arrives before the next statement, so the final write must fail Stacked Borrows.
//@compile-flags: -Zkmiri-toml=dev/test_utils/no-paging.toml

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

static mut STATE: u32 = 0;

fn handler() {
    unsafe {
        *core::ptr::addr_of_mut!(STATE) += 1;
    }
}

fn entry(kind: u32, _line: u32) {
    assert_eq!(kind, irq::IPI);
    handler();
}

fn main() {
    irq::register_entry(entry);
    irq::enable();
    let r = unsafe { &mut *core::ptr::addr_of_mut!(STATE) };
    *r = 1;
    irq::raise();
    *r = 2; //~ ERROR: attempting a write access
}
