//@compile-flags: -Zkmiri-toml=dev/test_utils/user-flow.toml

//! Signal handlers of a user program that is a Rust function (see
//! user-flow-fork), as the kernel delivers signals (see user-script-signal): it
//! saves the registers on the user stack, with the return address under them,
//! and resumes the context at the handler. The handler runs on top of the
//! program, may itself be interrupted by another one, and ends in
//! `rt_sigreturn`, after which the program goes on where it was. A system call
//! that a signal interrupted, the kernel may restart: by itself, or as
//! `restart_syscall` (219).

#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

#[path = "../../../dev/test_utils/user_flow.rs"]
mod user_flow;

use user_flow::*;
use user_step::{SYSCALL, UserEntry, UserPosition, start, user_step};

const KILL: usize = 62;
const SIGACTION: usize = 13;
const SIGRETURN: usize = 15;
const PAUSE: usize = 34;
const RESTART: usize = 219;
const STACK: usize = 0x8000;
/// The size of the signal frame that the kernel puts on the user stack.
const FRAME: usize = 0x200;

fn handler(data: *const u8) {
    let [signal, info, context, _] = start_words(data);
    syscall(100, &[signal, info, context]);
    if signal == 10 {
        // Interrupted by the other signal.
        assert_eq!(syscall(KILL, &[1, 12]), 0);
        syscall(101, &[signal]);
    }
    syscall(SIGRETURN, &[]);
    unreachable!()
}

fn program(_: *const u8) {
    let local = [1usize, 2, 3];
    for signal in [10, 12] {
        syscall(SIGACTION, &[signal, address_of(handler)]);
    }
    assert_eq!(syscall(KILL, &[1, 10]), 0);
    // Interrupted twice before it returns.
    assert_eq!(syscall(PAUSE, &[7]), 5);
    exit(local.iter().sum())
}

/// What the kernel saves for `rt_sigreturn`: where the program goes on, and why
/// it entered the kernel.
type Saved = (usize, UserPosition, UserEntry);

fn main() {
    let mut pos = UserPosition { sp: STACK, ..start(address_of(program), 0) };
    let mut why = UserEntry::default();
    let mut handlers = [0; 16];
    let mut saved: Vec<Saved> = Vec::new();
    let mut pauses = 0;
    let mut calls = Vec::new();
    loop {
        assert_eq!(user_step(1, &mut pos, &mut why), SYSCALL);
        let [nr, a0, a1, a2, ..] = why.words;
        calls.push((nr, a0, a1, a2));
        pos.values = [0; 4];
        let mut signal = 0;
        match nr {
            EXIT => break,
            SIGACTION => handlers[a0] = a1,
            KILL => signal = a1,
            SIGRETURN => {
                let (frame, back, call) = saved.pop().unwrap();
                assert_eq!(pos.sp, frame, "the frame is at the stack pointer");
                (pos, why) = (back, call);
                continue;
            }
            PAUSE | RESTART if pauses < 2 => {
                pauses += 1;
                why.words[0] = [PAUSE, RESTART][pauses - 1];
                pos.pc -= 2;
                signal = 12;
            }
            PAUSE | RESTART => pos.values[0] = 5,
            _ => {}
        }
        if signal != 0 {
            let frame = pos.sp - FRAME;
            saved.push((frame, pos, why));
            pos.pc = handlers[signal];
            // Where the processor pushes the return address, the kernel does.
            pos.sp = if cfg!(target_arch = "x86_64") { frame - 8 } else { frame };
            pos.values = [signal, 0x7000, 0x7100, 0];
        }
    }
    // A function may have several addresses.
    assert!(handlers[10] != 0 && handlers[12] != 0);
    let on_12 = [(100, 12, 0x7000, 0x7100), (SIGRETURN, 0, 0, 0)];
    let mut want = vec![(SIGACTION, 10, handlers[10], 0)];
    want.extend([(SIGACTION, 12, handlers[12], 0), (KILL, 1, 10, 0)]);
    want.extend([(100, 10, 0x7000, 0x7100), (KILL, 1, 12, 0)]);
    want.extend(on_12);
    want.extend([(101, 10, 0, 0), (SIGRETURN, 0, 0, 0), (PAUSE, 7, 0, 0)]);
    want.extend(on_12);
    want.push((PAUSE, 7, 0, 0));
    want.extend(on_12);
    want.extend([(RESTART, 7, 0, 0), (EXIT, 6, 0, 0)]);
    assert_eq!(calls, want);
}
