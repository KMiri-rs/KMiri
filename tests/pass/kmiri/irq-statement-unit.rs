//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-statement-unit.toml -Zmiri-permissive-provenance
// With `unit = "statement"`, the injection counters count statements and
// terminators, so timer interrupts also arrive in the middle of basic blocks. So
// do the interrupts of two devices, which `[[irq.inject]]` entries hold back
// until a point of `mix`. The interrupted code computes the same result as with
// interrupts disabled. The numbers in the expected output are part of the test:
// they show where the lines arrived, and after how many timer interrupts.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/irq_lines.rs"]
mod irq_lines;

use std::sync::atomic::{AtomicUsize, Ordering};

static SEEN: [AtomicUsize; 3] = [AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0)];

fn entry(kind: u32, line: u32) {
    let i = match (kind, line) {
        (irq::TIMER, 0) => {
            irq::next_tick();
            0
        }
        (irq::LINE, 3) => {
            irq_lines::clear(irq_lines::DEV3);
            1
        }
        (irq::LINE, 7) => {
            irq_lines::clear(irq_lines::DEV7);
            2
        }
        _ => panic!("unexpected interrupt {kind}, {line}"),
    };
    if kind == irq::LINE {
        irq::ack_line(line);
    }
    SEEN[i].fetch_add(1, Ordering::Relaxed);
}

#[inline(never)]
fn mix(mut x: u64, i: u64) -> u64 {
    x ^= i;
    x = x.rotate_left(5);
    x ^= x >> 3;
    x
}

fn main() {
    irq::register_entry(entry);
    for (device, line) in [(irq_lines::DEV3, 3), (irq_lines::DEV7, 7)] {
        irq_lines::init(device);
        irq::unmask_line(line);
        irq_lines::raise(device);
    }
    irq::start_timer();
    let mut x = 0u64;
    let mut i = 0u64;
    while SEEN.iter().any(|s| s.load(Ordering::Relaxed) == 0) {
        x = mix(x, i);
        i += 1;
    }
    irq::disable();
    let mut y = 0u64;
    for j in 0..i {
        y = mix(y, j);
    }
    assert_eq!(x, y);
}
