//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-run-held.toml

//! An interrupt that an `[[irq.inject]]` entry holds back has not come yet: it
//! does not stop a `run` step of the user script (see user-script-run-periodic).
//! The timer, set to 1 ms, is held until the kernel reaches
//! `hold_point`, so the program computes its 2 ms in one go and the timer
//! interrupts the kernel there afterwards.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicUsize, Ordering};

#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_step::*;

static HANDLED: AtomicUsize = AtomicUsize::new(0);

fn entry(kind: u32, _line: u32) {
    assert_eq!(kind, irq::TIMER);
    irq::stop_timer();
    HANDLED.fetch_add(1, Ordering::SeqCst);
}

#[inline(never)]
fn hold_point() -> usize {
    HANDLED.load(Ordering::SeqCst)
}

fn main() {
    irq::register_entry(entry);
    irq::disable();
    irq::set_timer(irq::now() + 1_000_000);

    let (mut pos, mut why) = (UserPosition::default(), UserEntry::default());
    let mut ran = 0;
    loop {
        match user_step(0, &mut pos, &mut why) {
            SYSCALL => {
                assert_eq!(why.words[0], 60);
                break;
            }
            // The program ran: back in user mode, where interrupts are on.
            RAN => {
                ran += 1;
                irq::enable();
                assert_eq!(HANDLED.load(Ordering::SeqCst), 0, "held until hold_point");
                assert_eq!(hold_point(), 1);
                irq::disable();
            }
            event => panic!("event {event}"),
        }
    }
    assert_eq!(ran, 1, "the held timer did not stop the program");
}
