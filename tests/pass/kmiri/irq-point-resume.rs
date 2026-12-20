//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-point-resume.toml -Zmiri-permissive-provenance
// Interrupts at program points in the middle of a basic block: the interrupted
// function goes on with the statement that was next, so each statement runs
// exactly once. An `[[irq.inject]]` entry can raise any vector.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};

static COUNT: AtomicUsize = AtomicUsize::new(0);
static VECTORS: [AtomicU8; 3] = [AtomicU8::new(0), AtomicU8::new(0), AtomicU8::new(0)];

extern "Rust" fn entry(vector: u8) {
    let i = COUNT.fetch_add(1, Ordering::Relaxed);
    VECTORS[i].store(vector, Ordering::Relaxed);
}

// Each `^=` is one statement of bb0; running one twice or skipping one
// changes the result.
#[inline(never)]
fn resume_probe(seed: u32) -> u32 {
    let mut x = seed;
    x ^= 1;
    x ^= 2;
    x ^= 4;
    x ^= 8;
    x ^= 16;
    x
}

fn main() {
    irq::register_entry(entry);
    irq::start_timer(40);
    // The interrupt that `start_timer` waits for went to `entry` as well.
    COUNT.store(0, Ordering::Relaxed);
    assert_eq!(resume_probe(0), 31);
    assert_eq!(COUNT.load(Ordering::Relaxed), 3);
    let vectors: Vec<u8> = VECTORS.iter().map(|v| v.load(Ordering::Relaxed)).collect();
    assert_eq!(vectors, [40, 77, 40]);
}
