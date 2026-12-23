//@compile-flags: -Zkmiri-toml=dev/test_utils/user-flow.toml

//! A user program that is a Rust function (see user-flow-fork) is compiled with
//! the kernel and could name its objects, which no user program can reach.

#[path = "../../../dev/test_utils/user_flow.rs"]
mod user_flow;
#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_flow::*;
use user_step::{next_syscall, start};

use std::sync::atomic::{AtomicUsize, Ordering};

static OF_THE_KERNEL: AtomicUsize = AtomicUsize::new(1);

fn program(_: *const u8) {
    exit(OF_THE_KERNEL.load(Ordering::Relaxed)) //~ ERROR: which is memory of the kernel
}

fn main() {
    let mut pos = start(address_of(program), 0);
    loop {
        next_syscall(0, &mut pos);
        pos.values = [0; 4];
    }
}
