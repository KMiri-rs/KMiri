//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-lines.toml -Zmiri-permissive-provenance
//@error-in-other-file: all started CPUs are halted and no interrupt can wake them
//! A masked line does not wake a CPU that waits for an interrupt.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/irq_lines.rs"]
mod lines;

fn handler(_kind: u32, _line: u32) {}

fn main() {
    irq::register_entry(handler);
    lines::init(lines::DEV3);
    lines::raise(lines::DEV3);
    irq::halt();
}
