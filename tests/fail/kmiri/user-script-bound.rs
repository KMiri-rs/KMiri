//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-bound.toml

//! An `expect` of the user script (see user-script) can bound a result
//! instead of naming it: `>= 0` for a file descriptor. A result out of the
//! bound ends the run, as one that differs from an exact `expect` does.

#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_step::*;

fn main() {
    let mut regs = UserRegs::default();
    next_syscall(0, &mut regs);
    assert_eq!(regs.nr, 2);
    regs.ret = [-2isize as usize, 0, 0, 0];
    unsafe { kern_miri_user_step(0, &mut regs, [0; 3].as_mut_ptr()) }; //~ ERROR: system call 2 returned -2, expected >= 0
}
