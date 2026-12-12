//@compile-flags: -Zkmiri-toml=dev/test_utils/lapic.toml -Zmiri-permissive-provenance

//! Inter-processor interrupts through the local APIC of `[lapic]` (see
//! lapic-timer). Every CPU reaches its own local APIC at the same address.
//!
//! - A write to the low half of the interrupt command register sends its
//!   vector: to the CPU whose APIC ID is in the high half, to the sender
//!   itself, or to all CPUs but the sender (the destination shorthand).
//! - A vector sent to a CPU with interrupts off is pending in that CPU's
//!   request register until it is delivered.
//! - A CPU that was not started drops what is sent to it.
//! - The delivery status always reads idle.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/lapic.rs"]
mod lapic;
#[path = "../../../dev/test_utils/smp.rs"]
mod smp;

use std::hint::spin_loop;
use std::sync::atomic::{AtomicUsize, Ordering};

use lapic::*;

const TO_SELF: u32 = 1 << 18;
const TO_OTHERS: u32 = 3 << 18;
const DELIVERY_STATUS: u32 = 1 << 12;

/// The vectors that each CPU took, as bits (vector - 0x40).
static TAKEN: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];
/// The steps of CPU 1.
static STEP: AtomicUsize = AtomicUsize::new(0);

extern "Rust" fn entry(vector: u8) {
    TAKEN[smp::current()].fetch_or(1 << (vector - 0x40), Ordering::SeqCst);
}

fn taken(cpu: usize) -> usize {
    TAKEN[cpu].load(Ordering::SeqCst)
}

fn wait_for(step: usize) {
    while STEP.load(Ordering::Acquire) != step {
        spin_loop();
    }
}

fn second_cpu(_: usize) {
    assert_eq!(read(ID), 1 << 24, "its own local APIC");
    assert_eq!(taken(1), 0, "nothing from before it was started");
    irq::enable();
    STEP.store(1, Ordering::Release);
    wait_for(2);
}

fn main() {
    unsafe { utils::prepare_paging() };
    irq::register_entry(entry);
    assert_eq!(read(ID), 0);

    // To itself, with interrupts off: pending, then delivered.
    let guard = irq::IrqGuard::new();
    write(ICR_LOW, 0x41 | TO_SELF | DELIVERY_STATUS);
    assert_eq!(read(ICR_LOW), 0x41 | TO_SELF, "the delivery status reads idle");
    assert!(requested(0x41) && !requested(0x42));
    assert_eq!(taken(0), 0);
    drop(guard);
    assert_eq!(taken(0), 0b10);
    assert!(!requested(0x41));

    // CPU 1 is not started yet: dropped.
    write(ICR_HIGH, 1 << 24);
    write(ICR_LOW, 0x42);
    assert_eq!(read(ICR_HIGH), 1 << 24);

    smp::start_with_stack(1, second_cpu, 0, utils::LINEAR + 0x0620_0000);
    wait_for(1);

    // By APIC ID, and to all but the sender.
    write(ICR_HIGH, 1 << 24);
    write(ICR_LOW, 0x43);
    write(ICR_LOW, 0x44 | TO_OTHERS);
    while taken(1) != 0b11000 {
        spin_loop();
    }
    assert_eq!(taken(0), 0b10);
    STEP.store(2, Ordering::Release);
}
