//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-lines-trace.toml
//! A kernel may set up every line its interrupt controller could have: on a
//! line that no device is on, the primitives do nothing. The trace of `[irq]`
//! says so, which shows a kernel that passes something else than the number of
//! the line. (The empty slot of the config is a device in this sense.)

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

fn main() {
    irq::unmask_line(5);
    for line in [6, u32::MAX] {
        irq::set_line_target(line, 0);
        irq::unmask_line(line);
        irq::ack_line(line);
    }
}
