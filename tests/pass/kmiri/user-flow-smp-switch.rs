//@compile-flags: -Zkmiri-toml=dev/test_utils/smp2-switch-points.toml

//! A `[[smp.switch]]` point can lie in a user program that is a Rust function
//! (see user-flow-fork and smp-switch-point-every): the programs of the two CPUs
//! take turns at the entry of `turn`, before they make their system call.

#[path = "../../../dev/test_utils/smp.rs"]
mod smp;
#[path = "../../../dev/test_utils/user_flow.rs"]
mod user_flow;
#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use std::hint::spin_loop;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use user_flow::*;
use user_step::{next_syscall, start};

static LOG: [AtomicUsize; 5] = [const { AtomicUsize::new(usize::MAX) }; 5];
static LEN: AtomicUsize = AtomicUsize::new(0);
static DONE: AtomicBool = AtomicBool::new(false);

#[inline(never)]
fn turn(value: usize) {
    syscall(100 + value, &[]);
}

fn first(_: *const u8) {
    turn(0);
    turn(1);
    turn(2);
    exit(0)
}

fn second(_: *const u8) {
    turn(10);
    turn(11);
    exit(0)
}

/// Runs `program` to its exit, and notes its system calls in `LOG`.
fn run(ctx: usize, program: fn(*const u8)) {
    let mut pos = start(address_of(program), 0);
    loop {
        let (nr, _) = next_syscall(ctx, &mut pos);
        if nr == EXIT {
            break;
        }
        pos.values = [0; 4];
        LOG[LEN.fetch_add(1, Ordering::Relaxed)].store(nr - 100, Ordering::Relaxed);
    }
}

fn entry(_: usize) {
    run(1, second);
    DONE.store(true, Ordering::Release);
}

fn main() {
    smp::start(1, entry, 0);
    run(0, first);
    while !DONE.load(Ordering::Acquire) {
        spin_loop();
    }
    let log: Vec<usize> = LOG.iter().map(|value| value.load(Ordering::Relaxed)).collect();
    assert_eq!(log, [0, 10, 1, 11, 2]);
}
