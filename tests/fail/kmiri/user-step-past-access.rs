//@compile-flags: -Zkmiri-toml=dev/test_utils/user-step-registers.toml -Zmiri-permissive-provenance

//! After an access of the user program that the kernel handles, the program
//! makes the access: a kernel that moves the program counter on, as over a
//! system call, would make the program skip it.

#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_step::*;

fn main() {
    let mut regs = UserRegs { ret: [0, 0x200_0000, 0, 0], ..UserRegs::default() };
    let mut out = [0; 3];
    assert_eq!(user_step(1, &mut regs, &mut out), ACCESS);
    out[0] = 1;
    regs.pc += 8;
    unsafe { kern_miri_user_step(1, &mut regs, out.as_mut_ptr()) }; //~ ERROR: is no system call
}
