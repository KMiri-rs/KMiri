//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-branch.toml

//! The steps branch on what the kernel returned (see user-script): a check
//! with `else` goes on at another step when it fails, and `then` goes on at
//! another step after one. Here the program calls the kernel until it counts
//! 3, with a nap (another call) between the tries, and then exits.

#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_step::*;

fn main() {
    let mut regs = start_regs(0x40_1000, 0);
    let mut count = 0;
    let mut calls = Vec::new();
    loop {
        next_syscall(1, &mut regs);
        calls.push((regs.nr, regs.args[0]));
        regs.ret[0] = match regs.nr {
            60 => break,
            101 => {
                count += 1;
                count
            }
            _ => 0,
        };
    }
    assert_eq!(calls, [(101, 0), (35, 0), (101, 0), (35, 0), (101, 0), (102, 3), (60, 0)]);
}
