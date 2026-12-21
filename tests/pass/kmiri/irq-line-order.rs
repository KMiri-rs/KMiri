//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-lines.toml -Zmiri-permissive-provenance
//! Of the interrupts pending at once, the CPU takes the IPI, then the timer,
//! then the lines from the lowest number, whatever came first. The lines have
//! no priorities: while one is in service another interrupts its handler, once
//! the handler turns interrupts on.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/irq_lines.rs"]
mod lines;

use lines::*;

static mut RECEIVED: Vec<(u32, u32)> = Vec::new();
/// The handler of line 3 raises line 7.
static mut NEST: bool = false;

fn note(what: (u32, u32)) {
    unsafe { (*&raw mut RECEIVED).push(what) };
}

fn handler(kind: u32, line: u32) {
    note((kind, line));
    match (kind, line) {
        (irq::IPI, 0) => {}
        (irq::TIMER, 0) => irq::stop_timer(),
        (irq::LINE, 3) => {
            clear(DEV3);
            if unsafe { NEST } {
                raise(DEV7);
                irq::enable();
                std::hint::black_box(());
                note((irq::LINE, 0));
                irq::disable();
            }
            irq::ack_line(3);
        }
        (irq::LINE, 7) => {
            clear(DEV7);
            irq::ack_line(7);
        }
        _ => panic!("unexpected interrupt {kind}, {line}"),
    }
}

fn received() -> Vec<(u32, u32)> {
    std::mem::take(unsafe { &mut *&raw mut RECEIVED })
}

fn main() {
    irq::register_entry(handler);
    for (device, line) in [(DEV3, 3), (DEV7, 7)] {
        init(device);
        irq::unmask_line(line);
    }
    raise(DEV7);
    raise(DEV3);
    irq::set_timer(0);
    irq::raise();
    irq::enable();
    std::hint::black_box(());
    assert_eq!(received(), [(irq::IPI, 0), (irq::TIMER, 0), (irq::LINE, 3), (irq::LINE, 7)]);

    unsafe { NEST = true };
    raise(DEV3);
    std::hint::black_box(());
    assert_eq!(received(), [(irq::LINE, 3), (irq::LINE, 7), (irq::LINE, 0)]);
}
