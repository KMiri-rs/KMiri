//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-run.toml

//! A user program of the user script (see user-script) can run for a while
//! (`run = "<nanoseconds>"`): the machine's time moves on, and
//! `kern_miri_user_step` returns 2. The CPU was in user mode with interrupts
//! on all that time, so the kernel lets the interrupts that became pending in,
//! as interrupts from user mode: here the timer, set to 1 ms before
//! the program starts, fires during the program's first 2 ms. The interrupt
//! takes the CPU out of the program (2 is returned at 1 ms); the program
//! computes for the other millisecond when the kernel returns to it.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_step::*;

/// The CPU is in user mode.
static IN_USER: AtomicBool = AtomicBool::new(false);
/// The timer interrupts that arrived in user mode.
static FROM_USER: AtomicUsize = AtomicUsize::new(0);

fn entry(kind: u32, _line: u32) {
    assert_eq!(kind, irq::TIMER);
    assert!(IN_USER.load(Ordering::SeqCst), "the timer fired in kernel mode");
    irq::stop_timer();
    FROM_USER.fetch_add(1, Ordering::SeqCst);
}

fn main() {
    irq::register_entry(entry);
    irq::disable();
    let start = irq::now();
    irq::set_timer(start + 1_000_000);

    let (mut pos, mut why) = (UserPosition::default(), UserEntry::default());
    let mut ran = 0;
    loop {
        match user_step(0, &mut pos, &mut why) {
            SYSCALL if why.words[0] == 39 => pos.values[0] = 7,
            SYSCALL => break,
            // The program ran: back in user mode, where interrupts are on.
            RAN => {
                ran += 1;
                IN_USER.store(true, Ordering::SeqCst);
                irq::enable();
                irq::disable();
                IN_USER.store(false, Ordering::SeqCst);
                assert_eq!(FROM_USER.load(Ordering::SeqCst), 1, "the timer, once");
            }
            event => panic!("event {event}"),
        }
    }
    assert_eq!(ran, 3);
    let elapsed = irq::now() - start;
    assert!((2_500_000..2_600_000).contains(&elapsed), "{elapsed}");
}
