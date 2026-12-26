//! Two CPUs that take turns at random: the branches differ in the seed. In some
//! orders CPU 1 sees the flag and touches the data without anything that
//! orders the two, which is a data race; in others it does not.

#[path = "../../dev/test_utils/smp.rs"]
mod smp;

use std::cell::UnsafeCell;
use std::hint::spin_loop;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

struct Plain(UnsafeCell<u64>);
unsafe impl Sync for Plain {}

static DATA: Plain = Plain(UnsafeCell::new(0));
static GO: AtomicBool = AtomicBool::new(false);
static READY: AtomicBool = AtomicBool::new(false);
static DONE: AtomicBool = AtomicBool::new(false);
static ORDER: AtomicU64 = AtomicU64::new(0);

#[inline(never)]
fn booted() {}

#[inline(never)]
fn work(cpu: u64) {
    for _ in 0..20 {
        let order = ORDER.load(Ordering::Relaxed);
        ORDER.store(order.wrapping_mul(3).wrapping_add(cpu), Ordering::Relaxed);
    }
}

fn entry(_: usize) {
    while !GO.load(Ordering::Acquire) {
        spin_loop();
    }
    work(1);
    if READY.load(Ordering::Relaxed) {
        unsafe { *DATA.0.get() += 1 };
    }
    DONE.store(true, Ordering::Release);
}

fn main() {
    smp::start(1, entry, 0);
    for _ in 0..50 {
        spin_loop();
    }
    booted();
    GO.store(true, Ordering::Release);
    work(2);
    unsafe { *DATA.0.get() += 1 };
    READY.store(true, Ordering::Relaxed);
    while !DONE.load(Ordering::Acquire) {
        spin_loop();
    }
    println!("order={:x}", ORDER.load(Ordering::Relaxed));
}
