//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-race-load.toml -Zmiri-permissive-provenance -Zmiri-deterministic-concurrency

//! A user program reads a word of the kernel that it has mapped, and the
//! kernel wrote the word on another CPU with a plain write, synchronized with
//! nothing: the program may read while the kernel writes.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::thread;

unsafe extern "Rust" {
    fn kern_miri_user_step(
        ctx: usize,
        pc: *mut usize,
        prev_ret: usize,
        out: *mut [usize; 7],
    ) -> usize;
}

static mut WORD: u32 = 0;
static DONE: AtomicBool = AtomicBool::new(false);

fn main() {
    let word = (&raw mut WORD).expose_provenance();
    let cpu = thread::spawn(move || {
        unsafe { (word as *mut u32).write(5) };
        DONE.store(true, Relaxed);
    });
    // The write is over, but nothing tells this CPU so.
    while !DONE.load(Relaxed) {
        thread::yield_now();
    }
    let mut pc = 0;
    let mut out = [0usize; 7];
    // The program asks to read, the protection unit allows it, and it reads.
    assert_eq!(unsafe { kern_miri_user_step(0, &raw mut pc, word, &mut out) }, 3);
    unsafe { kern_miri_user_step(0, &raw mut pc, 1, &mut out) }; //~ ERROR: Data race detected between (1) non-atomic write on thread `unnamed-1` and (2) read by a user program on thread `main`
    cpu.join().unwrap();
}
