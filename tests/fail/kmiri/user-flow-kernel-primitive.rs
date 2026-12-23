//@compile-flags: -Zkmiri-toml=dev/test_utils/user-flow.toml

//! A user program that is a Rust function (see user-flow-fork) cannot call what
//! KMiri has for the kernel.

#[path = "../../../dev/test_utils/user_flow.rs"]
mod user_flow;
#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_flow::*;
use user_step::{next_syscall, start};

unsafe extern "Rust" {
    fn kern_miri_current_cpu() -> usize;
}

fn program(_: *const u8) {
    exit(unsafe { kern_miri_current_cpu() }) //~ ERROR: user program error: it calls `kern_miri_current_cpu`
}

fn main() {
    let mut pos = start(address_of(program), 0);
    loop {
        next_syscall(0, &mut pos);
        pos.values = [0; 4];
    }
}
