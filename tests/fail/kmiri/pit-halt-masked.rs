//@compile-flags: -Zkmiri-toml=dev/test_utils/pit.toml
//@error-in-other-file: all started CPUs are halted and no interrupt can wake them

//! The PIT runs from the start, but its pin of the I/O APIC is masked: its
//! changes wake no CPU, and a CPU that halts is reported rather than waited
//! for forever.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

fn main() {
    irq::halt();
}
