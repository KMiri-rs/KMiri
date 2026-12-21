//@compile-flags: -Zkmiri-toml=dev/test_utils/user-step-registers.toml -Zmiri-permissive-provenance

//! The port layer answers an access of the user program in `out[0]`, with 1 or
//! 0. One that forgets it leaves the address there, which is no answer.

#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_step::*;

fn main() {
    let mut regs = UserRegs { ret: [0, 0x200_0000, 0, 0], ..UserRegs::default() };
    let mut out = [0; 3];
    assert_eq!(user_step(1, &mut regs, &mut out), ACCESS);
    unsafe { kern_miri_user_step(1, &mut regs, out.as_mut_ptr()) }; //~ ERROR: the answer to an access
}
