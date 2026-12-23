//@compile-flags: -Zkmiri-toml=dev/test_utils/user-step-signal-restart.toml

//! A signal interrupts a system call, and its handler runs before the program
//! goes on. The values that the kernel hands to the program are the arguments
//! of the handler then, and the result of the system call later: neither
//! disturbs the other.
//!
//! - The handler gets its three arguments, and the system call returns to the
//!   program what the kernel saved with the signal frame.
//! - The kernel wants the interrupted call made again as `restart_syscall`,
//!   and before the program does so a signal arrives. The handler enters the
//!   kernel for reasons of its own, but the kernel saved why the program had,
//!   with where it was: the program then makes the call that was asked for.

#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_step::*;

const ARGS: [usize; 3] = [10, 0x7000, 0x7100];
const STACK: usize = 0x8000;
const FRAME: usize = 0x200;

fn run(restart: bool) -> Vec<[usize; 4]> {
    let ctx = 1 + restart as usize;
    let mut pos = UserPosition { sp: STACK, ..start(0x40_1000, 0) };
    let mut why = UserEntry::default();
    let mut handler = 0;
    let mut saved = None;
    let mut calls = Vec::new();
    loop {
        assert_eq!(user_step(ctx, &mut pos, &mut why), SYSCALL);
        let [nr, a0, a1, a2, ..] = why.words;
        calls.push([nr, a0, a1, a2]);
        match nr {
            60 => return calls,
            13 => (handler, pos.values) = (a1, [0; 4]),
            7 => {
                if restart {
                    pos.pc -= 2;
                    why.words[0] = 219;
                } else {
                    pos.values[0] = 5;
                }
                saved = Some((pos, why));
                pos.pc = handler;
                pos.sp -= FRAME + 8;
                pos.values[..3].copy_from_slice(&ARGS);
            }
            15 => (pos, why) = saved.take().unwrap(),
            219 => pos.values[0] = 5,
            _ => pos.values = [0; 4],
        }
    }
}

fn main() {
    let start = [[13, 10, 0x6b6c_0000, 0x6b6c_0010], [7, 1, 2, 0], [100, 10, 0x7000, 0x7100], [15, 0, 0, 0]];
    assert_eq!(run(false), [&start[..], &[[60, 5, 0, 0]]].concat());
    // The second program of the config, the same as the first.
    let calls = run(true);
    assert_eq!(calls[1..], [&start[1..], &[[219, 0, 0, 0], [60, 5, 0, 0]]].concat());
}
