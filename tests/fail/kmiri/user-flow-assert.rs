//@compile-flags: -Zkmiri-toml=dev/test_utils/user-flow.toml

//! A failed assertion in a user program that is a Rust function (see
//! user-flow-fork) is an error of the program: the panic handler of the kernel
//! does not run.

#[path = "../../../dev/test_utils/user_flow.rs"]
mod user_flow;
#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_flow::*;
use user_step::{next_syscall, start};


fn program(_: *const u8) {
    assert_eq!(syscall(100, &[]), 1); //~ ERROR: user program error: it panicked
    exit(0)
}

fn main() {
    std::panic::set_hook(Box::new(|_| println!("the kernel panicked")));
    let mut pos = start(address_of(program), 0);
    loop {
        next_syscall(0, &mut pos);
        pos.values = [0; 4];
    }
}
