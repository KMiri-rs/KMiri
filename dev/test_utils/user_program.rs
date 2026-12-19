//! The port layer of the user-script-race tests, and their other CPUs: a machine without a page
//! table, whose protection unit lets the program access everything.

unsafe extern "Rust" {
    fn kern_miri_user_step(
        ctx: usize,
        pc: *mut usize,
        prev_ret: usize,
        out: *mut [usize; 7],
    ) -> usize;
}

/// Runs the program of the user context `ctx` up to its next system call and
/// returns the number of that. `start` is the register the program starts with.
#[allow(dead_code)]
pub fn user(ctx: usize, pc: &mut usize, start: usize) -> usize {
    let mut ret = start;
    loop {
        let mut out = [0usize; 7];
        match unsafe { kern_miri_user_step(ctx, pc, ret, &mut out) } {
            0 => {
                // Past the system call instruction.
                *pc += 4;
                return out[0];
            }
            // The protection unit allows the access.
            3 => ret = 1,
            event => panic!("event {event}"),
        }
    }
}

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::thread;

static GO: [AtomicBool; 8] = [const { AtomicBool::new(false) }; 8];
static RAN: [AtomicBool; 8] = [const { AtomicBool::new(false) }; 8];

/// Another CPU, which runs `f` when `release(n)` lets it. The two flags are
/// relaxed and the thread is started before anything happens, so neither CPU
/// is synchronized with what the other does.
#[allow(dead_code)]
pub fn cpu<T: Send + 'static>(
    n: usize,
    f: impl FnOnce() -> T + Send + 'static,
) -> thread::JoinHandle<T> {
    thread::spawn(move || {
        while !GO[n].load(Relaxed) {
            thread::yield_now();
        }
        let value = f();
        RAN[n].store(true, Relaxed);
        value
    })
}

/// Lets CPU `n` run, and goes on when it is through.
#[allow(dead_code)]
pub fn release(n: usize) {
    GO[n].store(true, Relaxed);
    while !RAN[n].load(Relaxed) {
        thread::yield_now();
    }
}
