//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-point-resume.toml -Zmiri-permissive-provenance
// Interrupts at program points in the middle of a basic block: the interrupted
// function goes on with the statement that was next, so each statement runs
// exactly once. An `[[irq.inject]]` entry can also hold back the interrupt of a
// device until such a point.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/irq_lines.rs"]
mod irq_lines;

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

static COUNT: AtomicUsize = AtomicUsize::new(0);
/// The kind and the line of each interrupt.
static SEEN: [[AtomicU32; 2]; 3] = [const { [const { AtomicU32::new(0) }; 2] }; 3];

fn entry(kind: u32, line: u32) {
    if kind == irq::TIMER {
        irq::next_tick();
    } else {
        irq_lines::clear(irq_lines::DEV3);
        irq::ack_line(line);
    }
    let i = COUNT.fetch_add(1, Ordering::Relaxed);
    SEEN[i][0].store(kind, Ordering::Relaxed);
    SEEN[i][1].store(line, Ordering::Relaxed);
}

// Each `^=` is one statement of bb0; running one twice or skipping one
// changes the result.
#[inline(never)]
fn resume_probe(seed: u32) -> u32 {
    let mut x = seed;
    x ^= 1;
    x ^= 2;
    x ^= 4;
    x ^= 8;
    x ^= 16;
    x
}

fn main() {
    irq::register_entry(entry);
    irq::start_timer();
    irq_lines::init(irq_lines::DEV3);
    irq::unmask_line(3);
    irq_lines::raise(irq_lines::DEV3);
    assert_eq!(resume_probe(0), 31);
    assert_eq!(COUNT.load(Ordering::Relaxed), 3);
    let seen = SEEN.each_ref().map(|s| s.each_ref().map(|x| x.load(Ordering::Relaxed)));
    assert_eq!(seen, [[irq::TIMER, 0], [irq::LINE, 3], [irq::TIMER, 0]]);
}
