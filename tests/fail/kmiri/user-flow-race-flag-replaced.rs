//@compile-flags: -Zkmiri-toml=dev/test_utils/user-flow-smp2.toml -Zmiri-permissive-provenance

//! As `user-flow-sync`, but a plain store of the reader replaced the word of
//! the writer before the reader loads it: the load is synchronized with
//! nothing, and the kernel, which reads the data for the reader, races with
//! its write for the writer.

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
static STORED: AtomicBool = AtomicBool::new(false);

fn writer(data: *const u8) {
    let [ready, ..] = start_words(data);
    syscall(1, &[7]);
    UPtr::<u32>::new(ready).atomic_store(1);
    exit(0)
}

fn reader(data: *const u8) {
    let [ready, ..] = start_words(data);
    UPtr::<u32>::new(ready).store(2);
    assert_eq!(UPtr::<u32>::new(ready).atomic_load(), 2);
    exit(syscall(2, &[]) as usize)
}

/// Runs `program` to its exit; returns its exit code.
fn run(ctx: usize, program: fn(*const u8)) -> usize {
    let mut pos = start(address_of(program), 0);
    pos.values[0] = (&raw const READY).expose_provenance();
    let mut why = UserEntry::default();
    loop {
        match (user_step(ctx, &mut pos, &mut why), why.words[0]) {
            (SYSCALL, EXIT) => return why.words[1],
            (SYSCALL, 1) => unsafe { DATA = why.words[1] as u32 },
            (SYSCALL, _) => pos.values[0] = unsafe { DATA } as usize, //~ ERROR: Data race detected
            (ACCESS, _) => why.words[3] = 1,
            event => panic!("event {event:?}"),
        }
    }
}

fn other_cpu(_: usize) {
    run(1, writer);
    // Orders nothing.
    STORED.store(true, Ordering::Relaxed);
}

fn main() {
    smp::start(1, other_cpu, 0);
    while !STORED.load(Ordering::Relaxed) {}
    run(2, reader);
}
