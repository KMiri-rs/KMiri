//@compile-flags: -Zkmiri-toml=dev/test_utils/lapic-irq-tick.toml -Zmiri-permissive-provenance

//! The periodic injection counter of `[irq]` (`tick_interval_basic_blocks`)
//! makes the timer of the CPU's local APIC expire early: time moves on to
//! when the count reaches zero, and the local APIC sends the vector of its
//! timer entry as it does when that time comes by itself.
//!
//! - A timer that does not run gives nothing.
//! - Before the CPU has taken an interrupt of its timer, the counter leaves
//!   the timer alone: the kernel may be measuring its rate with a long count.
//! - In one-shot mode the timer expires once and stays at 0.
//! - In periodic mode it expires again and again.
//! - A masked entry gives nothing, and time does not jump.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/lapic.rs"]
mod lapic;

use std::hint::spin_loop;
use std::sync::atomic::{AtomicUsize, Ordering};

use lapic::*;

const VECTOR: u8 = 0x40;
/// A second, in counts of the timer: by itself the timer expires after as
/// many basic blocks, more than a test runs.
const SECOND: u32 = 1_000_000_000;
static RUNS: AtomicUsize = AtomicUsize::new(0);

extern "Rust" fn entry(vector: u8) {
    assert_eq!(vector, VECTOR);
    RUNS.fetch_add(1, Ordering::SeqCst);
}

fn runs() -> usize {
    RUNS.load(Ordering::SeqCst)
}

/// Several intervals of the counter.
fn spin() {
    for _ in 0..1000 {
        spin_loop();
    }
}

fn main() {
    unsafe { utils::prepare_paging() };
    irq::register_entry(entry);
    write(LVT_TIMER, VECTOR.into());
    write(DIVIDE, DIVIDE_BY_1);

    // Not running.
    spin();
    assert_eq!(runs(), 0);

    // No interrupt of the timer yet: a count of a second is left to run.
    write(INITIAL_COUNT, SECOND);
    spin();
    assert_eq!(runs(), 0);
    assert!(read(CURRENT_COUNT) > SECOND - 100_000, "time did not jump");

    // The timer expires by itself.
    write(INITIAL_COUNT, 2000);
    while runs() < 1 {
        spin_loop();
    }

    // One-shot: a second from now.
    write(INITIAL_COUNT, SECOND);
    assert!(read(CURRENT_COUNT) > SECOND - 1000);
    spin();
    assert_eq!(runs(), 2);
    assert_eq!(read(CURRENT_COUNT), 0, "time went on to when the timer expired");
    spin();
    assert_eq!(runs(), 2, "the timer no longer runs");

    // Periodic: every second.
    write(LVT_TIMER, u32::from(VECTOR) | LVT_PERIODIC);
    write(INITIAL_COUNT, SECOND);
    while runs() < 5 {
        spin_loop();
    }

    // Masked.
    write(LVT_TIMER, u32::from(VECTOR) | LVT_PERIODIC | LVT_MASKED);
    write(INITIAL_COUNT, SECOND);
    let before = runs();
    spin();
    assert_eq!(runs(), before);
    assert!(read(CURRENT_COUNT) > SECOND - 100_000, "time did not jump");
}
