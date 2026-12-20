//@compile-flags: -Zkmiri-toml=dev/test_utils/kernel-fallible-race-free.toml -Zmiri-permissive-provenance -Zmiri-preemption-rate=0

//! A copy or a fill of the kernel that may fault (`kern_miri_copy` and
//! `kern_miri_fill` with a fault record) is natively an assembly routine with
//! an exception table entry, with which the kernel reaches memory that a user
//! program has too. It is no access of Rust code: an atomic access of the
//! kernel on another CPU, another such routine and a user program are no data
//! race with it.

#[path = "../../../dev/test_utils/user_program.rs"]
mod utils;

use std::ptr;
use std::sync::atomic::{AtomicU32, Ordering::*};

use utils::*;

unsafe extern "Rust" {
    fn kern_miri_copy(dst: *mut u8, src: *const u8, len: usize, fault: *mut [usize; 2]) -> usize;
    fn kern_miri_fill(dst: *mut u8, value: u8, len: usize, fault: *mut [usize; 2]) -> usize;
}

static WORDS: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];

/// A copy that may fault, and does not.
fn copy(dst: *mut u8, src: *const u8, len: usize) {
    let mut fault = [0usize; 2];
    assert_eq!(unsafe { kern_miri_copy(dst, src, len, &mut fault) }, len);
    assert_eq!(fault, [0, 0]);
}

fn main() {
    let words = (&raw const WORDS).expose_provenance();
    let loads_before = cpu(0, || WORDS[0].load(Acquire));
    let loads_after = cpu(1, || WORDS[0].load(Acquire));
    let copies = cpu(2, move || copy(ptr::with_exposed_provenance_mut(words), [0x22; 8].as_ptr(), 8));
    let program = cpu(3, move || {
        let mut pc = 0;
        user(0, &mut pc, words)
    });
    let words = ptr::with_exposed_provenance_mut::<u8>(words);

    // The kernel loads a word atomically, then a copy that may fault writes it...
    release(0);
    copy(words, [0x11; 8].as_ptr(), 8);
    // ... and the other way round.
    release(1);

    // Two CPUs write the words with such routines.
    release(2);
    let mut fault = [0usize; 2];
    assert_eq!(unsafe { kern_miri_fill(words, 0x33, 8, &mut fault) }, 8);

    // A user program writes the first word, and such a copy reads the words.
    release(3);
    let mut read = [0u8; 8];
    copy(read.as_mut_ptr(), words, 8);
    assert_eq!(read, [7, 0, 0, 0, 0x33, 0x33, 0x33, 0x33]);

    assert_eq!(loads_before.join().unwrap(), 0);
    assert_eq!(loads_after.join().unwrap(), 0x1111_1111);
    copies.join().unwrap();
    assert_eq!(program.join().unwrap(), 1);
}
