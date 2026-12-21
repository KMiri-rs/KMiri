//@compile-flags: -Zkmiri-toml=dev/test_utils/smp2-no-switch.toml
//@error-in-other-file: CPU 2
//! An IPI to a CPU that the machine does not have.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

fn main() {
    irq::send_ipi(1);
    irq::send_ipi(2);
}
