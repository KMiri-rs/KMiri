//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-lines.toml
//@error-in-other-file: CPU 1
//! The target of a line is a CPU of the machine, which here has one.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

fn main() {
    irq::set_line_target(3, 0);
    irq::set_line_target(3, 1);
}
