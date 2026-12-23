//@compile-flags: -Zkmiri-toml=dev/test_utils/user-flow.toml

//! Undefined behavior in a user program that is a Rust function (see
//! user-flow-fork) is an error of the program, not of the kernel.

#[path = "../../../dev/test_utils/user_flow.rs"]
mod user_flow;
#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_flow::*;
use user_step::{next_syscall, start};

fn program(_: *const u8) {
    let local = [1usize, 2, 3];
    let n = syscall(100, &[]) as usize + 3;
    exit(unsafe { local.as_ptr().add(n).read() }) //~ ERROR: user program error: memory access failed
}

fn main() {
    let mut pos = start(address_of(program), 0);
    loop {
        next_syscall(0, &mut pos);
        pos.values = [0; 4];
    }
}
