//@compile-flags: -Zkmiri-toml=dev/test_utils/clint.toml -Zmiri-permissive-provenance
//@error-in-other-file: all started CPUs are halted and no interrupt can wake them
//! A masked timer interrupt does not wake a halted CPU, as RISC-V `wfi` waits
//! only for interrupts that `mie` enables.

#[path = "../../../dev/test_utils/clint.rs"]
mod clint;
#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

extern "Rust" fn handler(_vector: u8) {}

fn main() {
    irq::register_entry(handler);
    irq::set_source_enabled(clint::TIMER, false);
    clint::set_mtimecmp(0, clint::mtime() + 10);
    irq::enable();
    irq::halt();
}
