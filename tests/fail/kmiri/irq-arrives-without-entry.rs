//@error-in-other-file: the kernel registered no interrupt entry
//@compile-flags: -Zkmiri-toml=dev/test_utils/no-paging.toml
//! An interrupt that arrives while the kernel has interrupts on but registered
//! no interrupt entry (`kern_miri_register_irq_entry`) has nowhere to go. On
//! hardware the CPU would take it through whatever its interrupt table holds;
//! KMiri reports it.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

fn main() {
    irq::raise();
    // Off since the machine started: the interrupt waits.
    std::hint::black_box(());
    irq::enable();
}
