//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-race-write.toml -Zmiri-permissive-provenance -Zmiri-deterministic-concurrency

//! A user program writes a word of the kernel that it has mapped, and the
//! kernel reads the word on another CPU with a plain read, synchronized with
//! nothing: the program may write while the kernel reads.

#[path = "../../../dev/test_utils/user_program.rs"]
mod utils;

use std::thread;

use utils::*;

static mut WORD: u32 = 0;

fn main() {
    let word = (&raw mut WORD).expose_provenance();
    let cpu = thread::spawn(move || unsafe { (word as *const u32).read() }); //~ ERROR: Data race detected between (1) write by a user program on thread `main` and (2) non-atomic read on thread `unnamed-1`
    let mut pc = 0;
    assert_eq!(user(0, &mut pc, word), 1);
    cpu.join().unwrap();
}
