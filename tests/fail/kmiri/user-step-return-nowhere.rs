//@compile-flags: -Zkmiri-toml=dev/test_utils/user-step-return-nowhere.toml

//! A function of the user program (a signal handler, see user-script-signal)
//! returns to code of the program, which has to have steps.

#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_step::*;

fn main() {
    let mut regs = UserRegs::default();
    unsafe { kern_miri_user_step(1, &mut regs, [0; 3].as_mut_ptr()) }; //~ ERROR: the address of no `[[handler]]`
}
