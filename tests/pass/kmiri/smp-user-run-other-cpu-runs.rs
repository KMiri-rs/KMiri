//@compile-flags: -Zkmiri-toml=dev/test_utils/smp2-user-run.toml -Zmiri-permissive-provenance

//! While a user program computes on CPU 1 (`run = "100000"`: 100 µs), CPU 0
//! keeps running, as the CPUs of a machine run at the same time: the
//! machine's time goes by as CPU 0 executes, and the program's run ends when
//! 100 µs of it have passed. CPU 0 gets through as much as it executes in
//! those 100 µs (one basic block is a nanosecond on x86) before the program
//! is done.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/smp.rs"]
mod smp;

use std::hint::spin_loop;
use std::sync::atomic::{AtomicBool, Ordering};

unsafe extern "Rust" {
    fn kern_miri_user_step(
        ctx: usize,
        pc: *mut usize,
        prev_ret: usize,
        out: *mut [usize; 7],
    ) -> usize;
}

/// The program counter of the user context, where KMiri keeps the program's place in its steps.
static mut PC: usize = 0;
/// The program has exited.
static DONE: AtomicBool = AtomicBool::new(false);

/// CPU 1: runs the user program to its exit.
fn user_cpu(_: usize) {
    irq::disable();
    loop {
        let mut out = [0usize; 7];
        match unsafe { kern_miri_user_step(0, &raw mut PC, 0, &mut out) } {
            0 => {
                assert_eq!(out[0], 60, "the program's exit");
                break;
            }
            // The program ran: back in user mode, where interrupts are on.
            2 => {
                irq::enable();
                irq::disable();
            }
            event => panic!("event {event}"),
        }
    }
    DONE.store(true, Ordering::Release);
}

fn main() {
    smp::start(1, user_cpu, 0);
    let mut rounds = 0u64;
    while !DONE.load(Ordering::Acquire) {
        rounds += 1;
        spin_loop();
    }
    // A round of this loop is a few basic blocks: 100 µs are thousands of them.
    assert!(rounds > 1000, "CPU 0 went round {rounds} times while the program computed for 100 µs");
}
