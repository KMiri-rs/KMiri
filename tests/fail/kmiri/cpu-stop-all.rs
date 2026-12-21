//@compile-flags: -Zkmiri-toml=dev/test_utils/no-paging.toml
//@error-in-other-file: all started CPUs are halted and no interrupt can wake them
//! Once every CPU has stopped for good, the run ends, whatever interrupt is
//! still to come.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

unsafe extern "Rust" {
    fn kern_miri_cpu_stop() -> !;
}

fn handler(_kind: u32, _line: u32) {}

fn main() {
    irq::register_entry(handler);
    irq::start_timer();
    irq::raise();
    unsafe { kern_miri_cpu_stop() }
}
