//@compile-flags: -Zkmiri-toml=dev/test_utils/user-flow.toml

//! A user program that is a Rust function (see user-flow-fork) ends with a
//! system call. One that returns has nowhere to go.

#[path = "../../../dev/test_utils/user_flow.rs"]
mod user_flow;
#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_flow::*;
use user_step::{next_syscall, start};

fn program(_: *const u8) {
    syscall(100, &[]);
} //~ ERROR: user program error: its function returned

fn main() {
    let mut pos = start(address_of(program), 0);
    loop {
        next_syscall(0, &mut pos);
        pos.values = [0; 4];
    }
}
