//@compile-flags: -Zkmiri-toml=dev/test_utils/user-irq.toml -Zmiri-permissive-provenance

//! An interrupt that is pending when the kernel returns to user mode arrives
//! there, before the program's next step: `kern_miri_user_step` returns 2 with
//! the arguments that the interrupt entry gets for an interrupt of the kernel.
//!
//! - One arrives at a time, in the order in which the CPU takes them; a line is
//!   in service then, and a masked one does not come.
//! - Interrupts are off when the call returns: the others that are pending wait
//!   until the kernel turns interrupts on, or returns to user mode.
//! - What the program was about to do is not lost: it has the result of its
//!   last system call, and makes the call that the kernel asked for in place of
//!   an interrupted one.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/irq_lines.rs"]
mod lines;
#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use std::sync::atomic::{AtomicUsize, Ordering};

use lines::*;
use user_step::*;

static IN_KERNEL: AtomicUsize = AtomicUsize::new(0);

fn entry(kind: u32, line: u32) {
    assert_eq!((kind, line), (irq::LINE, 3));
    clear(DEV3);
    irq::ack_line(3);
    IN_KERNEL.fetch_add(1, Ordering::SeqCst);
}

const TIMER: (usize, usize, usize) = (INTERRUPT, irq::TIMER as usize, 0);
const IPI: (usize, usize, usize) = (INTERRUPT, irq::IPI as usize, 0);
const LINE3: (usize, usize, usize) = (INTERRUPT, irq::LINE as usize, 3);

fn main() {
    irq::register_entry(entry);
    irq::disable();
    init(DEV3);
    irq::unmask_line(3);

    let (mut pos, mut why) = (UserPosition::default(), UserEntry::default());
    let mut next = |pos: &mut UserPosition, restart: bool| {
        if restart {
            pos.pc -= 2;
            why.words[0] = 219;
        }
        let kind = user_step(1, pos, &mut why);
        assert!(!irq::is_enabled());
        (kind, why.words[0], why.words[1])
    };

    // Three are pending when the program starts.
    raise(DEV3);
    irq::set_timer(irq::now());
    irq::raise();
    assert_eq!(next(&mut pos, false), IPI);
    assert_eq!(next(&mut pos, false), TIMER);
    irq::stop_timer();
    assert_eq!(next(&mut pos, false), LINE3);
    // In service, though the device is still active.
    assert_eq!(next(&mut pos, false), (SYSCALL, 1, 0));
    clear(DEV3);
    irq::ack_line(3);

    // Between a system call and what the program does with its result.
    pos.values[0] = 5;
    irq::raise();
    assert_eq!(next(&mut pos, false), IPI);
    // A masked line.
    irq::mask_line(3);
    raise(DEV3);
    assert_eq!(next(&mut pos, false), (SYSCALL, 2, 5));

    // The kernel turns interrupts on first: this one is the kernel's.
    irq::unmask_line(3);
    irq::enable();
    std::hint::black_box(());
    irq::disable();
    assert_eq!(IN_KERNEL.load(Ordering::SeqCst), 1);
    assert_eq!(next(&mut pos, false), (SYSCALL, 7, 1));

    // Before a system call that is made again under another number.
    irq::raise();
    assert_eq!(next(&mut pos, true), IPI);
    assert_eq!(next(&mut pos, false), (SYSCALL, 219, 0));
    assert_eq!(next(&mut pos, false), (SYSCALL, 60, 0));
    assert_eq!(IN_KERNEL.load(Ordering::SeqCst), 1);
}
