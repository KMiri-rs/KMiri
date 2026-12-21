//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-mask-on-write.toml

//! A `mask` of the user script (see user-script) says which bits a `check`
//! compares; on a `write` it is a mistake in the script.

#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_step::*;

fn main() {
    let mut regs = UserRegs::default();
    unsafe { kern_miri_user_step(0, &mut regs, [0; 3].as_mut_ptr()) }; //~ ERROR: `mask` belongs to a `check`
}
