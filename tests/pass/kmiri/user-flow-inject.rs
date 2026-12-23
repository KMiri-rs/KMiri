//@compile-flags: -Zkmiri-toml=dev/test_utils/user-flow-inject.toml

//! `[[irq.inject]]` can name a point in a user program that is a Rust function
//! (see user-flow-fork): the interrupt arrives there, once, and is what
//! `kern_miri_user_step` returns with. So can a point where the program goes on
//! after a system call; and `user = true` (see user-irq-inject) counts the
//! returns to user mode, before the program does anything.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/user_flow.rs"]
mod user_flow;
#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_flow::*;
use user_step::{INTERRUPT, SYSCALL, UserEntry, start, user_step};

fn entry(kind: u32, line: u32) {
    panic!("the interrupt {kind} {line} arrived in the kernel");
}

#[inline(never)]
fn in_user(n: usize) {
    syscall(100 + n, &[]);
}

#[inline(never)]
fn after_call() {
    syscall(200, &[]);
    syscall(201, &[]);
}

fn program(_: *const u8) {
    for n in 1..=3 {
        in_user(n);
    }
    after_call();
    exit(0)
}

fn main() {
    irq::register_entry(entry);
    irq::disable();
    irq::next_tick();
    irq::raise();
    let (mut pos, mut why) = (start(address_of(program), 0), UserEntry::default());
    let mut seen = Vec::new();
    while seen.last() != Some(&(SYSCALL, EXIT)) {
        let kind = user_step(0, &mut pos, &mut why);
        seen.push((kind, why.words[0]));
        if kind == INTERRUPT {
            irq::next_tick();
        } else {
            pos.values = [0; 4];
        }
    }
    let timer = (INTERRUPT, irq::TIMER as usize);
    assert_eq!(
        seen,
        [
            timer,
            (SYSCALL, 101),
            timer,
            (SYSCALL, 102),
            (SYSCALL, 103),
            (SYSCALL, 200),
            (INTERRUPT, irq::IPI as usize),
            (SYSCALL, 201),
            (SYSCALL, EXIT),
        ]
    );
}
