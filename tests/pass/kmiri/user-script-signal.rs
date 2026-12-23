//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-signal.toml

//! The kernel calls a function of the user program: a signal handler (see
//! user-script and user-script-fork). The steps give its address (`@name`)
//! to the kernel, which calls it as kernels do: it saves where
//! the program is and why it entered the kernel, and resumes the context at the
//! handler with its arguments, and with the signal frame on the user stack, under
//! the return address that it pushed. The handler takes its own steps, with
//! the values of the program, and returns (`ret`) to that address, the
//! restorer: the kernel hears nothing of that but that the return address is
//! gone from the stack. The restorer's step returns to the kernel, which finds
//! its frame at the stack pointer and puts back what it saved: the
//! program goes on where the signal came. A system call that the signal
//! interrupted, the kernel restarts: it moves the program counter back onto
//! the system call instruction, and the program makes the call again.
//!
//! The steps also branch on what the kernel returned (`else`, `then`): the
//! program calls the kernel until it counts 3.

#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_step::*;

const ENTRY: usize = 0x40_1000;
/// The arguments of the handler: the signal, the addresses of its siginfo
/// and its ucontext.
const ARGS: [usize; 3] = [10, 0x7000, 0x7100];
const STACK: usize = 0x8000;
/// The size of the signal frame that the kernel puts on the user stack.
const FRAME: usize = 0x200;

fn main() {
    let mut pos = UserPosition { sp: STACK, tls: 0x55, ..start(ENTRY, 0) };
    let mut why = UserEntry::default();
    let (mut handler, mut restorer) = (0, 0);
    // What signal delivery saved, as on the user stack.
    let mut saved = Vec::new();
    let (mut pauses, mut count) = (0, 0);
    let mut calls = Vec::new();
    loop {
        assert_eq!(user_step(1, &mut pos, &mut why), SYSCALL);
        assert_eq!(pos.tls, 0x55);
        let [nr, a0, a1, a2, ..] = why.words;
        calls.push((nr, a0, a1, a2));
        let mut signal = false;
        match nr {
            60 => break,
            13 => {
                (handler, restorer) = (a1, a2);
                pos.values[0] = 0;
            }
            62 => {
                pos.values[0] = 0;
                signal = true;
            }
            // rt_sigreturn: back to where the signal came.
            15 => {
                let frame;
                let sp = pos.sp;
                (frame, pos, why) = saved.pop().unwrap();
                assert_eq!(sp, frame, "the frame is at the stack pointer");
                continue;
            }
            // The first pause is interrupted by a signal whose handler wants
            // the call restarted: the kernel puts the program counter back
            // onto the `syscall` instruction.
            34 if pauses == 0 => {
                pauses += 1;
                pos.pc -= 2;
                signal = true;
            }
            34 => pos.values[0] = 5,
            101 => {
                count += 1;
                pos.values[0] = count;
            }
            _ => pos.values[0] = 0,
        }
        if signal {
            // The frame, and under it the return address (8 bytes).
            let frame = pos.sp - FRAME;
            saved.push((frame, pos, why));
            pos.pc = handler;
            pos.sp = frame - 8;
            pos.values[..3].copy_from_slice(&ARGS);
        }
    }
    // The handlers, in the order of their tables.
    assert_eq!((handler, restorer), (0x6b6c_0000, 0x6b6c_0010));
    let on_usr1 = [(100, 10, 0x7000, 0), (15, 0, 0, 0)];
    let mut want = vec![(13, 10, handler, restorer), (62, 1, 10, 0)];
    want.extend(on_usr1);
    want.push((34, 0, 0, 0));
    want.extend(on_usr1);
    want.extend([(34, 0, 0, 0), (101, 0, 0, 0), (35, 0, 0, 0), (101, 0, 0, 0), (35, 0, 0, 0)]);
    want.extend([(101, 0, 0, 0), (102, 3, 0, 0), (60, 0, 0, 0)]);
    assert_eq!(calls, want);
}
