//@compile-flags: -Zkmiri-toml=dev/test_utils/user-irq-inject.toml

//! The kernel returns to user mode with interrupts off: an interrupt that
//! arrived between turning them on and `kern_miri_user_step` would be the
//! kernel's.

//@error-in-other-file: interrupts are on

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_step::*;

fn main() {
    irq::enable();
    user_step(1, &mut UserPosition::default(), &mut UserEntry::default());
}
