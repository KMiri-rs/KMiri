//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-entry.toml

//! Which of the config's programs a new user context takes: the one whose
//! `entry` is the address that the kernel starts the context at, as the
//! kernel takes that address from the binary it loaded. The order in which
//! the kernel first runs its processes is its scheduler's, and need not be
//! the order of the config. A context that the kernel puts back to the entry
//! of a program (it restarts the process) starts the program again.

#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_step::*;

const ENTRY_A: usize = 0x40_1000;
const ENTRY_B: usize = 0x80_1000;

/// Resumes the user context `ctx` with `ret` in its first register, and
/// returns its system call.
fn resume(ctx: usize, regs: &mut UserRegs, ret: usize) -> (usize, usize) {
    regs.ret[0] = ret;
    next_syscall(ctx, regs);
    (regs.nr, regs.args[0])
}

fn main() {
    // The kernel runs the process of the second program first.
    let (mut b, mut a) = (start_regs(ENTRY_B, 0), start_regs(ENTRY_A, 0));
    assert_eq!(resume(7, &mut b, 20), (2, 20));
    assert_eq!(resume(8, &mut a, 10), (1, 10));
    assert_eq!(resume(7, &mut b, 0), (3, 0));
    // It restarts that process: at the entry, with new registers.
    b.pc = ENTRY_B;
    assert_eq!(resume(7, &mut b, 21), (2, 21));
    assert_eq!(resume(7, &mut b, 0), (3, 0));
    assert_eq!(resume(8, &mut a, 0), (60, 0));
    assert_eq!(resume(7, &mut b, 0), (60, 0));
}
