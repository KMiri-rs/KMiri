//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-point-hold.toml
// A `hold` entry keeps a raised interrupt back until its program point, and
// lets it through after `max_hold_steps` if the point is not reached.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicUsize, Ordering};

static HANDLED_50: AtomicUsize = AtomicUsize::new(0);
static HANDLED_51: AtomicUsize = AtomicUsize::new(0);

extern "Rust" fn entry(vector: u8) {
    match vector {
        50 => HANDLED_50.fetch_add(1, Ordering::Relaxed),
        51 => HANDLED_51.fetch_add(1, Ordering::Relaxed),
        _ => panic!("unexpected vector {vector}"),
    };
}

#[inline(never)]
fn hold_point() -> usize {
    HANDLED_50.load(Ordering::Relaxed)
}

#[inline(never)]
fn never_called() {}

fn main() {
    irq::register_entry(entry);
    irq::raise(50);
    let before = HANDLED_50.load(Ordering::Relaxed);
    let at_point = hold_point();
    assert_eq!((before, at_point), (0, 1));

    irq::raise(51);
    let mut spins = 0;
    while HANDLED_51.load(Ordering::Relaxed) == 0 {
        spins += 1;
        assert!(spins < 1000);
    }
    if spins == usize::MAX {
        never_called();
    }
}
