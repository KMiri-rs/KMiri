//@compile-flags: -Zkmiri-toml=dev/test_utils/user-step-registers.toml -Zmiri-permissive-provenance

//! After an access of the user program that the kernel handles, the program
//! makes the access: a kernel that moves the program counter on, as over a
//! system call, would make the program skip it.

#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_step::*;

fn main() {
    let mut pos = UserPosition { values: [0, 0x200_0000, 0, 0], ..UserPosition::default() };
    let mut why = UserEntry::default();
    assert_eq!(user_step(1, &mut pos, &mut why), ACCESS);
    why.words[3] = 1;
    pos.pc += 8;
    unsafe { kern_miri_user_step(1, &mut pos, &mut why) }; //~ ERROR: is no system call
}
