//@compile-flags: -Zkmiri-toml=dev/test_utils/user-step-restart.toml

//! The kernel restarts a system call by moving the program counter back onto
//! its instruction (see user-script-signal).
//!
//! - The program makes the call again as its step has it, whatever the kernel
//!   left in the registers of the number and the arguments.
//! - With 219 there, `restart_syscall` of x86-64, the program makes that call
//!   instead, without arguments (Linux goes on with a `poll` that a signal
//!   interrupted this way, with the time that is left). What it returns is
//!   what the step returns.

#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_step::*;

fn main() {
    let mut regs = start_regs(0x40_1000, 0);
    next_syscall(1, &mut regs);
    assert_eq!((regs.nr, &regs.args[..3]), (7, &[1, 2, 0][..]));

    // Over the instruction, which has 2 bytes, and back onto it.
    regs.pc -= 2;
    regs.nr = 1000;
    regs.args = [9; 6];
    next_syscall(1, &mut regs);
    assert_eq!((regs.nr, regs.args), (7, [1, 2, 0, 0, 0, 0]));

    // Twice: `restart_syscall` may be interrupted too.
    for _ in 0..2 {
        regs.pc -= 2;
        regs.nr = 219;
        next_syscall(1, &mut regs);
        assert_eq!((regs.nr, regs.args), (219, [0; 6]));
    }

    regs.ret = [5, 0, 0, 0];
    next_syscall(1, &mut regs);
    assert_eq!((regs.nr, regs.args[0]), (60, 5));
}
