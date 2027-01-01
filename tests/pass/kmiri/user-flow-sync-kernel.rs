//@compile-flags: -Zkmiri-toml=dev/test_utils/user-flow-smp2.toml -Zmiri-permissive-provenance

//! A user program and the kernel synchronize through an atomic word that they
//! share, as two CPUs of the kernel do: what one wrote before it stored the
//! word, the other reads with a plain read once it has loaded it. In both
//! directions, through a compare-exchange of the program that goes on with the
//! release sequence of the kernel, and where a store of the kernel replaced
//! the word of the program, which another CPU may still load.

#[path = "../../../dev/test_utils/smp.rs"]
mod smp;
#[path = "../../../dev/test_utils/user_flow.rs"]
mod user_flow;
#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use std::sync::atomic::{AtomicU32, Ordering};

use user_flow::*;
use user_step::{ACCESS, SYSCALL, UserEntry, start, user_step};

static mut DATA: [u32; 5] = [0; 5];
static WORDS: [AtomicU32; 5] = [const { AtomicU32::new(0) }; 5];

/// System calls: the kernel reads, or writes, `DATA` for the program.
const READ: usize = 1;
const WRITE: usize = 2;
/// The kernel loads `WORDS` for the program, relaxed.
const LOAD: usize = 3;

fn word(words: usize, i: usize) -> UPtr<u32> {
    UPtr::new(words).at(i)
}

fn program(data: *const u8) {
    let [words, ..] = start_words(data);
    // Once the program saw the new value, the kernel on this CPU loads no old one.
    while word(words, 4).atomic_load() == 0 {}
    assert_eq!(syscall(LOAD, &[4]), 1);
    // The kernel stores, the program loads.
    while word(words, 0).atomic_load() == 0 {}
    assert_eq!(syscall(READ, &[0]), 7);
    // The program stores, the kernel loads.
    syscall(WRITE, &[1, 8]);
    word(words, 1).atomic_store(1);
    // The program goes on with the release sequence of the kernel.
    while word(words, 2).compare_exchange(1, 2) != 1 {}
    assert_eq!(syscall(READ, &[2]), 9);
    // The kernel replaces the word.
    syscall(WRITE, &[3, 10]);
    word(words, 3).atomic_store(1);
    exit(0)
}

fn run() {
    let mut pos = start(address_of(program), 0);
    pos.values[0] = (&raw const WORDS).expose_provenance();
    let mut why = UserEntry::default();
    loop {
        let [nr, i, value, ..] = why_after(&mut pos, &mut why);
        match nr {
            EXIT => return assert_eq!(i, 0),
            READ => pos.values[0] = unsafe { DATA[i] } as usize,
            LOAD => pos.values[0] = WORDS[i].load(Ordering::Relaxed) as usize,
            WRITE => unsafe { DATA[i] = value as u32 },
            _ => unreachable!(),
        }
    }
}

/// The words of the next system call of the program.
fn why_after(pos: &mut user_step::UserPosition, why: &mut UserEntry) -> [usize; 7] {
    loop {
        match user_step(1, pos, why) {
            SYSCALL => return why.words,
            ACCESS => why.words[3] = 1,
            event => panic!("event {event}"),
        }
    }
}

fn other_cpu(_: usize) {
    WORDS[4].store(1, Ordering::Relaxed);
    unsafe { DATA[0] = 7 };
    WORDS[0].store(1, Ordering::Release);

    while WORDS[1].load(Ordering::Acquire) == 0 {}
    assert_eq!(unsafe { DATA[1] }, 8);

    unsafe { DATA[2] = 9 };
    WORDS[2].store(1, Ordering::Release);
    // What the program released with its compare-exchange is there as well.
    while WORDS[2].load(Ordering::Acquire) != 2 {}

    // Whichever store it loads, of the program or of the other CPU, the write
    // of the kernel for the program came before.
    while WORDS[3].load(Ordering::Acquire) == 0 {}
    assert_eq!(unsafe { DATA[3] }, 10);
    WORDS[0].store(2, Ordering::Release);
}

fn main() {
    smp::start(1, other_cpu, 0);
    run();
    WORDS[3].store(2, Ordering::Release);
    while WORDS[0].load(Ordering::Acquire) != 2 {}
}
