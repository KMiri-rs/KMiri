//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-load-unnamed.toml

//! A `load` of the user script (see user-script) reads a value for later
//! steps; without a `name` none can use it, which is a mistake in the script.

#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_step::*;

fn main() {
    let (mut pos, mut why) = (UserPosition::default(), UserEntry::default());
    unsafe { kern_miri_user_step(0, &mut pos, &mut why) }; //~ ERROR: a `load` has a `size` and a `name`
}
