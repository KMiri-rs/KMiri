//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-bound.toml

//! An `expect` of the user script (see user-script) can bound a result
//! instead of naming it: `>= 0` for a file descriptor. A result out of the
//! bound ends the run, as one that differs from an exact `expect` does.

#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_step::*;

fn main() {
    let (mut pos, mut why) = (UserPosition::default(), UserEntry::default());
    assert_eq!(next_syscall(0, &mut pos).0, 2);
    pos.values = [-2isize as usize, 0, 0, 0];
    unsafe { kern_miri_user_step(0, &mut pos, &mut why) }; //~ ERROR: system call 2 returned -2, expected >= 0
}
