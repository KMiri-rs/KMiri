//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-run.toml

//! A user program of the user script (see user-script) can run for a while
//! (`run = "<nanoseconds>"`): the machine's time moves on, and an interrupt that
//! comes in that time takes the CPU out of the program: `kern_miri_user_step`
//! returns 2 and which interrupt it is. Here it is the timer, set to 1 ms before
//! the program starts, during the program's first 2 ms; the program computes for
//! the other millisecond when the kernel returns to it. The interrupt entry is
//! not called: it is for interrupts of the kernel.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_step::*;

fn entry(kind: u32, line: u32) {
    panic!("the interrupt {kind} {line} arrived in the kernel");
}

fn main() {
    irq::register_entry(entry);
    irq::disable();
    let start = irq::now();
    irq::set_timer(start + 1_000_000);

    let (mut pos, mut why) = (UserPosition::default(), UserEntry::default());
    let mut interrupts = 0;
    loop {
        match user_step(0, &mut pos, &mut why) {
            SYSCALL if why.words[0] == 39 => pos.values[0] = 7,
            SYSCALL => break,
            INTERRUPT => {
                assert_eq!(why.words[0], irq::TIMER as usize);
                let elapsed = irq::now() - start;
                assert!((1_000_000..1_050_000).contains(&elapsed), "{elapsed}");
                irq::stop_timer();
                interrupts += 1;
            }
            event => panic!("event {event}"),
        }
    }
    assert_eq!(interrupts, 1);
    let elapsed = irq::now() - start;
    assert!((2_500_000..2_600_000).contains(&elapsed), "{elapsed}");
}
