//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-race-write.toml -Zmiri-permissive-provenance -Zmiri-deterministic-concurrency

//! As user-script-race-kernel-read, in the other order: the kernel has read
//! the word on another CPU with a plain read when the program writes it.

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
        let _ = unsafe { (word as *const u32).read() };
        DONE.store(true, Relaxed);
    });
    // The read is over, but nothing tells this CPU so.
    while !DONE.load(Relaxed) {
        thread::yield_now();
    }
    let mut pc = 0;
    let mut out = [0usize; 7];
    // The program asks to write, the protection unit allows it, and it writes.
    assert_eq!(unsafe { kern_miri_user_step(0, &raw mut pc, word, &mut out) }, 3);
    unsafe { kern_miri_user_step(0, &raw mut pc, 1, &mut out) }; //~ ERROR: Data race detected between (1) non-atomic read on thread `unnamed-1` and (2) write by a user program on thread `main`
    cpu.join().unwrap();
}
