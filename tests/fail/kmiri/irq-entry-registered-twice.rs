// Registering even the same entry twice must abort, not silently replace it.
// No IRQ is raised; this checks the registration contract itself.
//@error-in-other-file: kern_miri_register_irq_entry: IRQ entry already registered
//@compile-flags: -Zkmiri-toml=dev/test_utils/no-paging.toml

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

fn entry(kind: u32, _line: u32) {
    assert_eq!(kind, irq::IPI);
}

fn main() {
    irq::register_entry(entry);
    irq::register_entry(entry);
}
