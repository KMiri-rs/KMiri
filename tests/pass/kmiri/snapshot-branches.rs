//@compile-flags: -Zkmiri-toml=dev/test_utils/snapshot-branches.toml
//! Two runs share their beginning (`[snapshot]`): each goes on from `booted` with
//! settings and memory of its own, and what it prints comes when it ends. The
//! rest is tested in `tests/snapshot.rs`.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicU32, Ordering};

static VALUE: AtomicU32 = AtomicU32::new(1);

fn entry(_kind: u32, _line: u32) {
    irq::next_tick();
    VALUE.fetch_add(1, Ordering::Relaxed);
}

#[inline(never)]
fn booted() {}

#[inline(never)]
fn read_slot() -> u32 {
    let mut x = VALUE.load(Ordering::Relaxed);
    x ^= 0;
    x ^= 0;
    x ^= 0;
    x
}

fn main() {
    irq::register_entry(entry);
    irq::start_timer();
    eprintln!("both");
    booted();
    let (first, second) = (read_slot(), read_slot());
    eprintln!("{first} {second}");
}
