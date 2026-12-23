//! The port layer of the user-script-race tests, and their other CPUs: a machine without a page
//! table, whose protection unit lets the program access everything.

#[path = "user_step.rs"]
mod user_step;

pub use user_step::*;

/// Runs the program of the user context `ctx` up to its next system call and
/// returns the number of that, which the kernel takes with the result 0.
#[allow(dead_code)]
pub fn user(ctx: usize, pos: &mut UserPosition) -> usize {
    let mut why = UserEntry::default();
    loop {
        match user_step(ctx, pos, &mut why) {
            SYSCALL => {
                pos.values = [0; 4];
                return why.words[0];
            }
            // The protection unit allows the access.
            ACCESS => why.words[3] = 1,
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
