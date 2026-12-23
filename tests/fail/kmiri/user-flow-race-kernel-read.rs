//@compile-flags: -Zkmiri-toml=dev/test_utils/user-flow-smp2.toml -Zmiri-permissive-provenance

//! A user program that is a Rust function (see user-flow-fork) writes memory
//! that the kernel reads with a plain read for another program, on another CPU.
//! The two programs know of each other only through a plain word: a data race
//! of the kernel, and reported as that, not as an error of a program.

#[path = "../../../dev/test_utils/smp.rs"]
mod smp;
#[path = "../../../dev/test_utils/user_flow.rs"]
mod user_flow;
#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use user_flow::*;
use user_step::{ACCESS, SYSCALL, UserEntry, start, user_step};

static mut DATA: u32 = 0;
static READY: AtomicU32 = AtomicU32::new(0);
static DONE: AtomicBool = AtomicBool::new(false);

fn writer(data: *const u8) {
    let [word, ready, ..] = start_words(data);
    UPtr::<u32>::new(word).store(7);
    UPtr::<u32>::new(ready).store(1);
    exit(0)
}

fn reader(data: *const u8) {
    let [word, ready, ..] = start_words(data);
    while UPtr::<u32>::new(ready).load() == 0 {}
    // The kernel reads the word for the program.
    exit(syscall(1, &[word]) as usize)
}

/// Runs `program` to its exit; returns its exit code.
fn run(ctx: usize, program: fn(*const u8)) -> usize {
    let words = [(&raw mut DATA).expose_provenance(), (&raw const READY).expose_provenance()];
    let mut pos = start(address_of(program), 0);
    pos.values[..2].copy_from_slice(&words);
    let mut why = UserEntry::default();
    loop {
        match (user_step(ctx, &mut pos, &mut why), why.words[0]) {
            (SYSCALL, EXIT) => return why.words[1],
            (SYSCALL, _) => {
                let word = std::ptr::with_exposed_provenance::<u32>(why.words[1]);
                pos.values[0] = unsafe { word.read() } as usize; //~ ERROR: Data race detected
            }
            (ACCESS, _) => why.words[3] = 1,
            event => panic!("event {event:?}"),
        }
    }
}

fn other_cpu(_: usize) {
    run(1, writer);
    DONE.store(true, Ordering::Relaxed);
}

fn main() {
    smp::start(1, other_cpu, 0);
    assert_eq!(run(2, reader), 7);
    while !DONE.load(Ordering::Relaxed) {}
}
