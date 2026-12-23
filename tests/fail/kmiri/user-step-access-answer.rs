//@compile-flags: -Zkmiri-toml=dev/test_utils/user-step-registers.toml -Zmiri-permissive-provenance

//! The kernel answers an access of the user program in `why`, with 1 or 0.
//! Anything else is no answer.

#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_step::*;

fn main() {
    let mut pos = UserPosition { values: [0, 0x200_0000, 0, 0], ..UserPosition::default() };
    let mut why = UserEntry::default();
    assert_eq!(user_step(1, &mut pos, &mut why), ACCESS);
    why.words[3] = 2;
    unsafe { kern_miri_user_step(1, &mut pos, &mut why) }; //~ ERROR: the answer to an access
}
