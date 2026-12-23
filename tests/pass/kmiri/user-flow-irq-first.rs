//@compile-flags: -Zkmiri-toml=dev/test_utils/no-paging.toml -Zmiri-permissive-provenance

//! An interrupt that is pending where the kernel returns to a user program that
//! is a Rust function (see user-flow-fork and user-irq) arrives before the
//! program does anything, and nothing of what it was about to do is lost: its
//! start, the result of its system call, an access to memory, and the system
//! call that the kernel put in place of an interrupted one.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/user_flow.rs"]
mod user_flow;
#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use std::sync::atomic::AtomicU32;

use user_flow::*;
use user_step::{ACCESS, INTERRUPT, SYSCALL, UserEntry, start, user_step};

static WORD: AtomicU32 = AtomicU32::new(0);

fn entry(kind: u32, line: u32) {
    panic!("the interrupt {kind} {line} arrived in the kernel");
}

fn program(data: *const u8) {
    let word = UPtr::<u32>::new(start_words(data)[0]);
    assert_eq!(syscall(100, &[]), 5);
    word.store(7);
    assert_eq!(syscall(101, &[1, 2]), 6);
    exit(word.load() as usize)
}

fn main() {
    irq::register_entry(entry);
    irq::disable();
    let mut pos = start(address_of(program), WORD.as_ptr().expose_provenance());
    let mut why = UserEntry::default();
    let mut restarted = false;
    let mut seen = Vec::new();
    loop {
        irq::raise();
        assert_eq!(user_step(0, &mut pos, &mut why), INTERRUPT);
        assert_eq!(why.words, [irq::IPI as usize, 0, 0, 0, 0, 0, 0]);
        let mut kind = user_step(0, &mut pos, &mut why);
        if kind == ACCESS {
            // The answer does not outlive an interrupt: the kernel is asked again.
            why.words[3] = 1;
            irq::raise();
            assert_eq!(user_step(0, &mut pos, &mut why), INTERRUPT);
            assert_eq!(user_step(0, &mut pos, &mut why), ACCESS);
            why.words[3] = 1;
            kind = user_step(0, &mut pos, &mut why);
        }
        assert_eq!(kind, SYSCALL);
        seen.push([why.words[0], why.words[1], why.words[2]]);
        match why.words[0] {
            EXIT => break,
            100 => pos.values = [5, 0, 0, 0],
            101 if !restarted => {
                restarted = true;
                pos.pc -= 2;
                why.words[0] = 219;
            }
            _ => pos.values = [6, 0, 0, 0],
        }
    }
    assert_eq!(seen, [[100, 0, 0], [101, 1, 2], [219, 1, 2], [EXIT, 7, 0]]);
}
