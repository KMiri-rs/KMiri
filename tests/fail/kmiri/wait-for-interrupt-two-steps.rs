//@error-in-other-file: all started CPUs are halted and no interrupt can wake them
//@compile-flags: -Zkmiri-toml=dev/test_utils/no-paging.toml
//! A kernel that turns interrupts on and then waits, in two steps, misses the interrupt that
//! was pending: it is taken in between, and nothing ends the wait. That is why
//! `kern_miri_wait_for_interrupt(true)` does both (`pass/kmiri/wait-for-interrupt-pending.rs`).

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

fn handler(_kind: u32, _line: u32) {}

fn main() {
    irq::register_entry(handler);
    irq::disable();
    irq::raise();
    irq::enable();
    irq::wait();
}
