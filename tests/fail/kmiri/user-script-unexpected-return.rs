//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-short.toml

//! A system call of the user script (see user-script) that returns another
//! value than the script expects ends the run: the kernel did not do what the
//! test wanted.

#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_step::*;

fn main() {
    let (mut pos, mut why) = (UserPosition::default(), UserEntry::default());
    assert_eq!(next_syscall(0, &mut pos).0, 39);
    pos.values = [5, 0, 0, 0];
    unsafe { kern_miri_user_step(0, &mut pos, &mut why) }; //~ ERROR: system call 39 returned 5, expected 7
}
