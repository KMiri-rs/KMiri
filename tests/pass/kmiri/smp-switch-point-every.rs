//@compile-flags: -Zkmiri-toml=dev/test_utils/smp2-switch-points.toml
//! A `[[smp.switch]]` point without `occurrence` moves execution to the other
//! CPU at each reach. With random CPU switches off, the two CPUs take turns at
//! the entry of `turn`.

#[path = "../../../dev/test_utils/smp.rs"]
mod smp;

use std::hint::spin_loop;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

static LOG: [AtomicUsize; 5] = [const { AtomicUsize::new(usize::MAX) }; 5];
static LEN: AtomicUsize = AtomicUsize::new(0);
static DONE: AtomicBool = AtomicBool::new(false);

/// Appends `value` to `LOG`.
#[inline(never)]
fn turn(value: usize) {
    let i = LEN.fetch_add(1, Ordering::Relaxed);
    LOG[i].store(value, Ordering::Relaxed);
}

fn entry(_: usize) {
    turn(10);
    turn(11);
    DONE.store(true, Ordering::Release);
}

fn main() {
    smp::start(1, entry, 0);
    turn(0);
    turn(1);
    turn(2);
    while !DONE.load(Ordering::Acquire) {
        spin_loop();
    }
    let log: Vec<usize> = LOG.iter().map(|value| value.load(Ordering::Relaxed)).collect();
    assert_eq!(log, [0, 10, 1, 11, 2]);
}
