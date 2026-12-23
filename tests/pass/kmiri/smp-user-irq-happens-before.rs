//@compile-flags: -Zkmiri-toml=dev/test_utils/smp2-user-run.toml

//! What a CPU did before it sent an IPI happens before `kern_miri_user_step`
//! returns with that IPI on the other CPU, whose user program it interrupts: the
//! kernel there reads the payload without a data race.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/smp.rs"]
mod smp;
#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use std::hint::spin_loop;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use user_step::*;

static mut PAYLOAD: usize = 0;
/// Relaxed, so that they order nothing.
static IN_USER: AtomicBool = AtomicBool::new(false);
static OBSERVED: AtomicUsize = AtomicUsize::new(0);

fn user_cpu(_: usize) {
    irq::disable();
    let (mut pos, mut why) = (UserPosition::default(), UserEntry::default());
    IN_USER.store(true, Ordering::Relaxed);
    assert_eq!(user_step(0, &mut pos, &mut why), INTERRUPT);
    assert_eq!(why.words[0], irq::IPI as usize);
    let payload = unsafe { PAYLOAD };
    assert_eq!(user_step(0, &mut pos, &mut why), SYSCALL);
    assert_eq!(why.words[0], 60, "the program's exit");
    OBSERVED.store(payload, Ordering::Relaxed);
}

fn main() {
    smp::start(1, user_cpu, 0);
    while !IN_USER.load(Ordering::Relaxed) {
        spin_loop();
    }
    unsafe { PAYLOAD = 0x1234_5678 };
    irq::send_ipi(1);
    while OBSERVED.load(Ordering::Relaxed) == 0 {
        spin_loop();
    }
    assert_eq!(OBSERVED.load(Ordering::Relaxed), 0x1234_5678);
}
