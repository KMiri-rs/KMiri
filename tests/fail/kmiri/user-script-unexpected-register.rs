//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-register.toml

//! A kernel whose system calls return in several registers (Tock's): a list in
//! `expect` checks them in order, and a further register that holds another
//! value than the script expects ends the run, as a wrong return value does
//! (user-script-unexpected-return).

#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_step::*;

fn main() {
    let mut regs = UserRegs::default();
    next_syscall(0, &mut regs);
    assert_eq!((regs.nr, regs.args[0]), (4, 1));
    regs.ret = [128, 6, 0, 0];
    unsafe { kern_miri_user_step(0, &mut regs, [0; 3].as_mut_ptr()) }; //~ ERROR: returned 6 in register 1, expected 7
}
