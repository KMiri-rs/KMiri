//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml

//! A kernel that enters user mode needs a user program: without a
//! `[[user.step]]` script (see user-script) there is none.

#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_step::*;

fn main() {
    let (mut pos, mut why) = (UserPosition::default(), UserEntry::default());
    unsafe { kern_miri_user_step(0, &mut pos, &mut why) }; //~ ERROR: has no `[[user.step]]` script
}
