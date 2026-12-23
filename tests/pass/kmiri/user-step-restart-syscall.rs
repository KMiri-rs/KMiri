//@compile-flags: -Zkmiri-toml=dev/test_utils/user-step-restart.toml

//! The kernel restarts a system call by moving the program counter back onto
//! its instruction (see user-script-signal).
//!
//! - The program makes the call again as its step has it, whatever the kernel
//!   left in the words of the arguments.
//! - With another number in `why`, the program makes that call instead,
//!   without arguments: `restart_syscall` (219 on x86-64), by which Linux goes
//!   on with a `poll` that a signal interrupted, with the time that is left.
//!   What it returns is what the step returns.

#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_step::*;

fn main() {
    let (mut pos, mut why) = (start(0x40_1000, 0), UserEntry::default());
    assert_eq!(user_step(1, &mut pos, &mut why), SYSCALL);
    assert_eq!(why.words, [7, 1, 2, 0, 0, 0, 0]);

    // Over the instruction, which has 2 bytes, and back onto it.
    pos.pc -= 2;
    why.words[1..].fill(9);
    assert_eq!(user_step(1, &mut pos, &mut why), SYSCALL);
    assert_eq!(why.words, [7, 1, 2, 0, 0, 0, 0]);

    // Twice: `restart_syscall` may be interrupted too.
    for _ in 0..2 {
        pos.pc -= 2;
        why.words[0] = 219;
        assert_eq!(user_step(1, &mut pos, &mut why), SYSCALL);
        assert_eq!(why.words, [219, 0, 0, 0, 0, 0, 0]);
    }

    pos.values = [5, 0, 0, 0];
    let (nr, args) = next_syscall(1, &mut pos);
    assert_eq!((nr, args[0]), (60, 5));
}
