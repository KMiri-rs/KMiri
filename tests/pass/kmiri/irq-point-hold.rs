//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-point-hold.toml
// A `hold` entry keeps a raised interrupt back until its program point, and
// lets it through after `max_hold_steps` if the point is not reached.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicUsize, Ordering};

static HANDLED_IPI: AtomicUsize = AtomicUsize::new(0);
static HANDLED_TIMER: AtomicUsize = AtomicUsize::new(0);

fn entry(kind: u32, _line: u32) {
    match kind {
        irq::IPI => HANDLED_IPI.fetch_add(1, Ordering::Relaxed),
        irq::TIMER => {
            irq::stop_timer();
            HANDLED_TIMER.fetch_add(1, Ordering::Relaxed)
        }
        _ => panic!("unexpected interrupt {kind}"),
    };
}

#[inline(never)]
fn hold_point() -> usize {
    HANDLED_IPI.load(Ordering::Relaxed)
}

#[inline(never)]
fn never_called() {}

fn main() {
    irq::register_entry(entry);
    irq::enable();
    irq::raise();
    let before = HANDLED_IPI.load(Ordering::Relaxed);
    let at_point = hold_point();
    assert_eq!((before, at_point), (0, 1));

    irq::set_timer(0);
    let mut spins = 0;
    while HANDLED_TIMER.load(Ordering::Relaxed) == 0 {
        spins += 1;
        assert!(spins < 1000);
    }
    if spins == usize::MAX {
        never_called();
    }
}
