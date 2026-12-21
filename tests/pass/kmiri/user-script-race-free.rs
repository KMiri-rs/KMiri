//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-race-free.toml -Zmiri-permissive-provenance -Zmiri-preemption-rate=0

//! A user program accesses memory of the kernel that it has mapped (a ring
//! buffer that the two share) while the kernel accesses it on another CPU.
//! What the kernel does there with atomic accesses is no data race with the
//! program, in either order and whatever the sizes of the two; nor is what
//! another program does there.

#[path = "../../../dev/test_utils/user_program.rs"]
mod utils;

use std::sync::atomic::{AtomicU32, Ordering::*};
use std::thread;

use utils::*;

static WORDS: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];

fn main() {
    let words = (&raw const WORDS).expose_provenance();
    // The program starts with the address of the words in its first register.
    let mut regs = start_regs(0, words);
    let loads_before = cpu(0, || WORDS[0].load(Acquire));
    let loads_after = cpu(1, || WORDS[0].load(Acquire));
    let stores = cpu(2, || {
        WORDS[1].store(1, Relaxed);
        WORDS[1].store(2, Relaxed);
    });
    let pair_before = cpu(3, || (WORDS[2].load(Relaxed), WORDS[3].load(Relaxed)));
    let pair_after = cpu(4, || (WORDS[2].load(Relaxed), WORDS[3].load(Relaxed)));
    // Another program, in another task.
    let other = cpu(5, move || user(1, &mut start_regs(0, words)));

    // The kernel loads the word, then the program writes it.
    release(0);
    assert_eq!(user(0, &mut regs), 1);
    // The program writes the word, then the kernel loads it.
    assert_eq!(user(0, &mut regs), 2);
    release(1);

    // The kernel's own stores to a word, on a CPU that is done with them.
    release(2);
    stores.join().unwrap();
    // The program writes the word: who loads it later gets what the program
    // wrote, not one of the stores from before.
    assert_eq!(user(0, &mut regs), 3);
    assert_eq!(thread::spawn(|| WORDS[1].load(Relaxed)).join().unwrap(), 7);

    // The program writes two words at once, and the kernel loads each: before...
    release(3);
    assert_eq!(user(0, &mut regs), 4);
    // ... and after.
    assert_eq!(user(0, &mut regs), 5);
    release(4);

    // The other program writes and reads the word that this one writes and reads.
    release(5);
    assert_eq!(user(0, &mut regs), 6);

    assert_eq!(loads_before.join().unwrap(), 0);
    assert_eq!(loads_after.join().unwrap(), 8);
    assert_eq!(pair_before.join().unwrap(), (0, 0));
    assert_eq!(pair_after.join().unwrap(), (0x1413_1211, 0x1817_1615));
    assert_eq!(other.join().unwrap(), 1);
    assert_eq!(WORDS[0].load(Relaxed), 10);
}
