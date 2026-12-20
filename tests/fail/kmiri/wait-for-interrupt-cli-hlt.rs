//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-timer.toml -Zmiri-permissive-provenance
//! On x86, `kern_miri_wait_for_interrupt(false)` with interrupts off is
//! `cli; hlt`: the local APIC timer keeps running, but no maskable interrupt
//! wakes the CPU, so it stays halted.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

unsafe extern "Rust" {
    fn kern_miri_wait_for_interrupt(enable_irq: bool);
}

extern "Rust" fn handler(vector: u8) {
    assert_eq!(vector, 32);
}

fn main() {
    irq::register_entry(handler);
    irq::start_timer(32);
    irq::disable();
    unsafe { kern_miri_wait_for_interrupt(false) }; //~ ERROR: all started CPUs are halted and no interrupt can wake them
}
