//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-short.toml

//! The user script (see user-script) must end with the program's exit: a
//! kernel that returns to user mode after its last step has nothing to run.

#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_step::*;

fn main() {
    let (mut pos, mut why) = (UserPosition::default(), UserEntry::default());
    next_syscall(0, &mut pos);
    pos.values = [7, 0, 0, 0];
    unsafe { kern_miri_user_step(0, &mut pos, &mut why) }; //~ ERROR: after the last step of the user script
}
