//@compile-flags: -Zkmiri-toml=dev/test_utils/pit.toml -Zmiri-permissive-provenance

//! The interrupts of the PIT's channel 0 through the I/O APIC (pin 2,
//! edge-triggered), counted over stretches of time in each mode: the counts
//! are those a bare-metal guest finds on QEMU 10.2.1 (q35, TCG;
//! `dev/qemu-reference/pit`), where the stretches are measured with channel 2.
//!
//! - Mode 3, count 2000: 1, 2, 3, 4, 50 and 51 interrupts in 500, 1500, 2500,
//!   3500, 49500 and 50500 ticks: one when the count is loaded, then one every
//!   half period.
//! - Mode 2, count 2000: 24 and 25 interrupts in 49500 and 50500 ticks; count
//!   1193: 2 in 3500 ticks. One a period.
//! - Modes 0, 1, 4 and 5, count 1000: one interrupt.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/pit.rs"]
mod pit;
#[path = "../../../dev/test_utils/ioapic_route.rs"]
mod ioapic_route;

use std::hint::spin_loop;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use ioapic_route::ioapic_route;
use pit::*;
use utils::*;

const VECTOR: u8 = 0x30;
/// When each interrupt came (the TSC, in nanoseconds).
static ARRIVALS: [AtomicU64; 64] = [const { AtomicU64::new(0) }; 64];
static COUNT: AtomicUsize = AtomicUsize::new(0);

extern "Rust" fn entry(vector: u8) {
    assert_eq!(vector, VECTOR);
    ARRIVALS[COUNT.fetch_add(1, Ordering::SeqCst)].store(tsc(), Ordering::SeqCst);
}

/// Ticks of the PIT's clock as nanoseconds.
fn ns(ticks: u64) -> u64 {
    ticks * 1_000_000_000 / 1_193_182
}

/// Sets channel 0 to `mode` with `count` and returns, for each of `spans`
/// (ticks, ascending), the interrupts in that many ticks from then. A
/// periodic mode wakes the halted CPU; for the others the CPU spins.
fn measure(mode: u8, count: u16, spans: &[u64], periodic: bool) -> Vec<usize> {
    // Quiet channel 0 (mode 0 with a count that expires at once), and take
    // what the previous setting left pending.
    program(0, 0, 2);
    let start = tsc();
    while tsc() - start < ns(200) {
        spin_loop();
    }
    irq::disable();
    COUNT.store(0, Ordering::SeqCst);
    program(0, mode, count);
    let start = tsc();
    irq::enable();
    while tsc() - start < ns(*spans.last().unwrap()) {
        if periodic {
            irq::halt();
        } else {
            spin_loop();
        }
    }
    irq::disable();
    let arrivals: Vec<u64> = (0..COUNT.load(Ordering::SeqCst))
        .map(|i| ARRIVALS[i].load(Ordering::SeqCst) - start)
        .collect();
    irq::enable();
    spans.iter().map(|&span| arrivals.iter().filter(|&&at| at < ns(span)).count()).collect()
}

fn main() {
    unsafe { prepare_paging() };
    irq::register_entry(entry);
    ioapic_route(2, VECTOR);

    assert_eq!(
        measure(3, 2000, &[500, 1500, 2500, 3500, 49500, 50500], true),
        [1, 2, 3, 4, 50, 51]
    );
    assert_eq!(measure(2, 2000, &[49500, 50500], true), [24, 25]);
    assert_eq!(measure(2, 1193, &[3500], true), [2]);
    for mode in [0, 1, 4, 5] {
        assert_eq!(measure(mode, 1000, &[1500], false), [1], "mode {mode}");
    }
}
