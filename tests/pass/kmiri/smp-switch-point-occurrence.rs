//@compile-flags: -Zkmiri-toml=dev/test_utils/smp2-switch-points.toml
//! A `[[smp.switch]]` point with `occurrence` moves execution to the other CPU
//! at that reach only, counting the reaches of both CPUs: CPU 0 reaches the
//! entry of `mark` the second time, and CPU 1 runs until it is done.

#[path = "../../../dev/test_utils/smp.rs"]
mod smp;

use std::hint::spin_loop;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

static LOG: [AtomicUsize; 5] = [const { AtomicUsize::new(usize::MAX) }; 5];
static LEN: AtomicUsize = AtomicUsize::new(0);
static DONE: AtomicBool = AtomicBool::new(false);

/// Appends `value` to `LOG`.
#[inline(never)]
fn mark(value: usize) {
    let i = LEN.fetch_add(1, Ordering::Relaxed);
    LOG[i].store(value, Ordering::Relaxed);
}

fn entry(_: usize) {
    mark(10);
    mark(11);
    DONE.store(true, Ordering::Release);
}

fn main() {
    smp::start(1, entry, 0);
    mark(0);
    mark(1);
    mark(2);
    while !DONE.load(Ordering::Acquire) {
        spin_loop();
    }
    let log: Vec<usize> = LOG.iter().map(|value| value.load(Ordering::Relaxed)).collect();
    assert_eq!(log, [0, 10, 11, 1, 2]);
}
