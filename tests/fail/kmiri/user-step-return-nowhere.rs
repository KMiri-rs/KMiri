//@compile-flags: -Zkmiri-toml=dev/test_utils/user-step-return-nowhere.toml

//! A function of the user program (a signal handler, see user-script-signal)
//! returns to code of the program, which has to have steps.

#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_step::*;

fn main() {
    let (mut pos, mut why) = (UserPosition::default(), UserEntry::default());
    unsafe { kern_miri_user_step(1, &mut pos, &mut why) }; //~ ERROR: the address of no `[[handler]]`
}
