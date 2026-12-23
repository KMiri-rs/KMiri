//@compile-flags: -Zkmiri-toml=dev/test_utils/user-step-entry.toml

//! What `kern_miri_user_step` tells of why a user program entered the kernel is
//! about this entry alone: the words that its kind does not use are 0. After a
//! system call with six arguments, an interrupt and a page fault show nothing
//! of them.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_step::*;

fn main() {
    let (mut pos, mut why) = (start(0x40_1000, 0), UserEntry::default());
    let mut next = || {
        // The kernel takes what it wants, and need not clear the rest.
        user_step(1, &mut pos, &mut why);
        (why.kind, why.words)
    };
    assert_eq!(next(), (SYSCALL, [7, 1, 2, 3, 4, 5, 6]));
    irq::raise();
    assert_eq!(next(), (INTERRUPT, [irq::IPI as usize, 0, 0, 0, 0, 0, 0]));
    assert_eq!(next(), (SYSCALL, [8, 1, 2, 3, 4, 5, 6]));
    assert_eq!(next(), (PAGE_FAULT, [0x4000_0000, 1, 0, 0, 0, 0, 0]));
}
