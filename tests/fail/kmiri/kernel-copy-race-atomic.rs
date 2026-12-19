//@compile-flags: -Zkmiri-toml=dev/test_utils/kernel-fallible-race.toml -Zmiri-permissive-provenance -Zmiri-deterministic-concurrency

//! `kern_miri_copy` without a fault record is the kernel's own `memcpy`, an
//! access of Rust code: it is a data race with an atomic load of another CPU
//! that is synchronized with nothing. (With a fault record it is not: see the
//! kernel-fallible-race-free test.)

use std::ptr;
use std::sync::atomic::{AtomicU32, Ordering::Acquire};
use std::thread;

unsafe extern "Rust" {
    fn kern_miri_copy(dst: *mut u8, src: *const u8, len: usize, fault: *mut [usize; 2]) -> usize;
}

static WORD: AtomicU32 = AtomicU32::new(0);

fn main() {
    let cpu = thread::spawn(|| WORD.load(Acquire)); //~ ERROR: Data race detected between (1) non-atomic write on thread `main` and (2) atomic load on thread `unnamed-1`
    let word = (&raw const WORD).cast_mut().cast::<u8>();
    assert_eq!(unsafe { kern_miri_copy(word, [1; 4].as_ptr(), 4, ptr::null_mut()) }, 4);
    cpu.join().unwrap();
}
