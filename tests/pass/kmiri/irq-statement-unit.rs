//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-statement-unit.toml -Zmiri-permissive-provenance
// With `unit = "statement"`, the injection counters count statements and
// terminators, so interrupts also arrive in the middle of basic blocks; random
// ones carry the vectors of `random_vectors`. The interrupted code computes
// the same result as with interrupts disabled.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicUsize, Ordering};

static SEEN: [AtomicUsize; 3] = [AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0)];

extern "Rust" fn entry(vector: u8) {
    let i = match vector {
        40 => 0,
        60 => 1,
        61 => 2,
        _ => panic!("unexpected vector {vector}"),
    };
    SEEN[i].fetch_add(1, Ordering::Relaxed);
}

fn mix(mut x: u64, i: u64) -> u64 {
    x ^= i;
    x = x.rotate_left(5);
    x ^= x >> 3;
    x
}

fn main() {
    irq::register_entry(entry);
    irq::start_timer(40);
    let mut x = 0u64;
    let mut i = 0u64;
    while SEEN.iter().any(|s| s.load(Ordering::Relaxed) == 0) {
        x = mix(x, i);
        i += 1;
    }
    irq::disable();
    let mut y = 0u64;
    for j in 0..i {
        y = mix(y, j);
    }
    assert_eq!(x, y);
}
