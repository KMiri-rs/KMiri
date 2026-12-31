//! Whether a weak compare-exchange fails is a random choice of the interpreter: the
//! branches that have a `seed` differ in it. Nothing else here is random.

use std::sync::atomic::{AtomicU64, Ordering};

static VALUE: AtomicU64 = AtomicU64::new(0);
static SUCCEEDED: AtomicU64 = AtomicU64::new(0);

#[inline(never)]
fn booted() {}

fn main() {
    booted();
    let mut succeeded = 0u64;
    for i in 0..64 {
        let done = VALUE.compare_exchange_weak(0, 0, Ordering::Relaxed, Ordering::Relaxed).is_ok();
        succeeded |= u64::from(done) << i;
    }
    // In memory, for the hash at the end.
    SUCCEEDED.store(succeeded, Ordering::Relaxed);
    println!("succeeded={succeeded:016x}");
}
