//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-run-periodic.toml

//! A `run` step of the user script (see user-script-run) is cut short by each
//! interrupt, as a program computing on hardware is: the timer, which the
//! kernel sets every millisecond, interrupts a program computing for 3 ms three
//! times, not once for the whole span. `kern_miri_user_step` returns 2 at each
//! interrupt, and the program computes for what is left when the kernel
//! returns to it.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_step::*;

fn main() {
    irq::disable();
    let mut deadline = irq::now() + 1_000_000;
    irq::set_timer(deadline);

    let (mut pos, mut why) = (UserPosition::default(), UserEntry::default());
    let mut interrupts = 0;
    loop {
        match user_step(0, &mut pos, &mut why) {
            SYSCALL => {
                assert_eq!(why.words[0], 60);
                break;
            }
            INTERRUPT => {
                assert_eq!(why.words[0], irq::TIMER as usize);
                interrupts += 1;
                deadline += 1_000_000;
                irq::set_timer(deadline);
            }
            event => panic!("event {event}"),
        }
    }
    // At 1, 2 and 3 ms: the kernel took a little of the time in between.
    assert_eq!(interrupts, 3, "the periodic timer, every millisecond");
}
