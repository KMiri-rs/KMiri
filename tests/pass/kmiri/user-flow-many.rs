//@compile-flags: -Zkmiri-toml=dev/test_utils/user-flow-small.toml

//! The stack of a user program that is a Rust function (see user-flow-fork) is
//! used again when the program is over: here the kernel runs many, one after the
//! other, in one context, with room for a few.

#[path = "../../../dev/test_utils/user_flow.rs"]
mod user_flow;
#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_flow::*;
use user_step::{next_syscall, start};

fn program(data: *const u8) {
    exit(start_words(data)[0])
}

const ENTRY: usize = 0x40_1000;

fn main() {
    entry_at(program, ENTRY);
    for n in 0..40 {
        let (nr, args) = next_syscall(0, &mut start(ENTRY, n));
        assert_eq!((nr, args[0]), (EXIT, n));
    }
}
