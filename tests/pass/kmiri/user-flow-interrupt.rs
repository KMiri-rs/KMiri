//@compile-flags: -Zkmiri-toml=dev/test_utils/user-flow.toml

//! A user program that is a Rust function (see user-flow-fork) computes, and
//! the timer interrupts it: interrupts are on in user mode, though they are off
//! where the kernel returns there. The interrupt is what `kern_miri_user_step`
//! returns with (see user-irq); the entry for interrupts of the kernel is not
//! called, and the program goes on afterwards where it was.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/user_flow.rs"]
mod user_flow;
#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_flow::*;
use user_step::{INTERRUPT, UserEntry, start, user_step};

fn entry(kind: u32, line: u32) {
    panic!("the interrupt {kind} {line} arrived in the kernel");
}

fn program(_: *const u8) {
    let mut sum = 0;
    for i in 0..1000usize {
        sum += std::hint::black_box(i);
    }
    exit(sum)
}

fn main() {
    irq::register_entry(entry);
    irq::disable();
    irq::set_timer(irq::now() + 500);
    let (mut pos, mut why) = (start(address_of(program), 0), UserEntry::default());
    let mut ticks = 0;
    while user_step(0, &mut pos, &mut why) == INTERRUPT {
        assert_eq!(why.words, [irq::TIMER as usize, 0, 0, 0, 0, 0, 0]);
        assert!(!irq::is_enabled());
        ticks += 1;
        irq::set_timer(irq::now() + 500);
    }
    irq::stop_timer();
    assert_eq!((why.words[0], why.words[1]), (EXIT, 499500));
    assert!(ticks > 3, "the timer stopped the program {ticks} times");
}
