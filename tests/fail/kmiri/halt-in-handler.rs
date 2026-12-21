//@error-in-other-file: called inside an interrupt handler
//@compile-flags: -Zkmiri-toml=dev/test_utils/no-paging.toml
//! Waiting for an interrupt inside an interrupt handler is not supported.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

fn handler(_kind: u32, _line: u32) {
    irq::halt();
}

fn main() {
    irq::register_entry(handler);
    irq::enable();
    irq::raise();
}
