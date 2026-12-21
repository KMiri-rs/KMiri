//@compile-flags: -Zkmiri-toml=dev/test_utils/no-paging.toml
//! Every interrupt reaches the one registered entry, which is told what it is.
//! Of two that are pending when interrupts are turned on, the IPI comes before
//! the timer, whichever was first. (`virtio-irq-lines.rs` has the lines of
//! devices, which come after both.)

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

static mut RECEIVED: Vec<(u32, u32)> = Vec::new();

fn entry(kind: u32, line: u32) {
    if kind == irq::TIMER {
        irq::stop_timer();
    }
    unsafe { (*&raw mut RECEIVED).push((kind, line)) };
}

fn main() {
    irq::register_entry(entry);
    irq::enable();
    {
        let _guard = irq::IrqGuard::new();
        irq::set_timer(0);
        irq::raise();
    }
    assert_eq!(unsafe { &*&raw const RECEIVED }, &[(irq::IPI, 0), (irq::TIMER, 0)]);
}
