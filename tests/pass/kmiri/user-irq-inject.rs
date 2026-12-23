//@compile-flags: -Zkmiri-toml=dev/test_utils/user-irq-inject.toml

//! An `[[irq.inject]]` entry with `user = true` delivers its interrupt in user
//! mode: raises it the n-th time that the kernel returns there, or holds it back
//! until the CPU is there.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_step::*;

fn entry(kind: u32, line: u32) {
    panic!("the interrupt {kind} {line} arrived in the kernel");
}

fn next(pos: &mut UserPosition) -> (usize, usize) {
    let mut why = UserEntry::default();
    let kind = user_step(1, pos, &mut why);
    if kind == INTERRUPT {
        irq::next_tick();
    }
    (kind, why.words[0])
}

#[inline(never)]
fn run_program(pos: &mut UserPosition) -> (usize, usize) {
    next(pos)
}

fn main() {
    irq::register_entry(entry);
    irq::disable();
    irq::next_tick();
    let timer = (INTERRUPT, irq::TIMER as usize);

    let mut pos = UserPosition::default();
    assert_eq!(run_program(&mut pos), (SYSCALL, 1));
    assert_eq!(next(&mut pos), (SYSCALL, 2));
    assert_eq!(run_program(&mut pos), timer);
    assert_eq!(run_program(&mut pos), timer);

    irq::raise();
    irq::enable();
    std::hint::black_box(());
    irq::disable();
    assert_eq!(run_program(&mut pos), (INTERRUPT, irq::IPI as usize));
    assert_eq!(run_program(&mut pos), (SYSCALL, 7));
}
