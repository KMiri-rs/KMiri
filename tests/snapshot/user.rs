//! The kernel starts whichever program there is: the branches differ in which
//! one that is.

#[path = "../../dev/test_utils/user_flow.rs"]
mod user_flow;
#[path = "../../dev/test_utils/user_step.rs"]
mod user_step;

use user_flow::*;
use user_step::{UserEntry, start, user_step};

const WRITE: usize = 1;

fn program_writes(_: *const u8) {
    for i in 0..3 {
        syscall(WRITE, &[i]);
    }
    exit(0)
}

fn program_exits(_: *const u8) {
    exit(3)
}

/// A bug of the kernel that only this one gets to.
fn program_unknown_call(_: *const u8) {
    syscall(7, &[]);
    exit(0)
}

fn program_never_ends(_: *const u8) {
    loop {
        syscall(WRITE + 1, &[]);
    }
}

fn main() {
    place(program_writes, usize::MAX);
    place(program_never_ends, usize::MAX);
    place(program_exits, usize::MAX);
    place(program_unknown_call, usize::MAX);
    let mut pos = start(0x40_1000, 0);
    let mut why = UserEntry::default();
    loop {
        assert_eq!(user_step(0, &mut pos, &mut why), user_step::SYSCALL);
        match why.words[0] {
            2 => {}
            WRITE => println!("write {}", why.words[1]),
            EXIT => break println!("exit {}", why.words[1]),
            _ => unsafe { std::hint::unreachable_unchecked() },
        }
        pos.values = [0; 4];
    }
}
