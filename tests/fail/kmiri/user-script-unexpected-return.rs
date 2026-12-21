//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-short.toml

//! A system call of the user script (see user-script) that returns another
//! value than the script expects ends the run: the kernel did not do what the
//! test wanted.

#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_step::*;

fn main() {
    let mut regs = UserRegs::default();
    next_syscall(0, &mut regs);
    assert_eq!(regs.nr, 39);
    regs.ret = [5, 0, 0, 0];
    unsafe { kern_miri_user_step(0, &mut regs, [0; 3].as_mut_ptr()) }; //~ ERROR: system call 39 returned 5, expected 7
}
