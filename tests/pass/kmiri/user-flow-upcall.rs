//@compile-flags: -Zkmiri-toml=dev/test_utils/user-flow.toml

//! A handler of a user program that is a Rust function (see user-flow-fork) may
//! return as a function does, without a system call: Tock's upcalls. The program
//! then goes on after the system call at whose end the kernel called the
//! handler, and the kernel hears of neither. The program says at which address
//! the handler is, as a kernel may want it inside the program's binary.

#[path = "../../../dev/test_utils/user_flow.rs"]
mod user_flow;
#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_flow::*;
use user_step::{next_syscall, start};

const YIELD: usize = 0;
const SUBSCRIBE: usize = 1;
const UPCALL: usize = 0x80_1000;

fn upcall(data: *const u8) {
    let [a, b, c, d] = start_words(data);
    if a == 1 {
        // A yield in the handler: another upcall runs on top of it.
        syscall(YIELD, &[]);
    }
    syscall(100 + a, &[b, c, d]);
}

fn exit_1(_: *const u8) {
    exit(1)
}

fn program(_: *const u8) {
    let local = 41;
    place(exit_1, UPCALL);
    for n in 1..=2 {
        // Again: the last one counts.
        place(upcall, UPCALL);
        syscall(SUBSCRIBE, &[UPCALL]);
        syscall(YIELD, &[]);
        syscall(200 + n, &[local + n]);
    }
    exit(0)
}

fn main() {
    let mut pos = start(address_of(program), 0);
    let mut handler = 0;
    let mut upcalls = 0;
    let mut calls = Vec::new();
    loop {
        let (nr, args) = next_syscall(1, &mut pos);
        calls.push((nr, args[0]));
        pos.values = [0; 4];
        match nr {
            EXIT => break,
            SUBSCRIBE => handler = args[0],
            YIELD => {
                upcalls += 1;
                pos.pc = handler;
                pos.values = [upcalls, 10 * upcalls, 0, 0];
            }
            _ => {}
        }
    }
    assert_eq!(
        calls,
        [
            (SUBSCRIBE, UPCALL),
            (YIELD, 0),
            (YIELD, 0),
            (102, 20),
            (101, 10),
            (201, 42),
            (SUBSCRIBE, UPCALL),
            (YIELD, 0),
            (103, 30),
            (202, 43),
            (EXIT, 0),
        ]
    );
}
