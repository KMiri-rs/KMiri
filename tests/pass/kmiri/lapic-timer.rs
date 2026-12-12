//@compile-flags: -Zkmiri-toml=dev/test_utils/lapic.toml -Zmiri-permissive-provenance

//! The local APIC of `[lapic]` (xAPIC mode, at 0xfee0_0000), as QEMU's:
//!
//! - The boot CPU's registers read as the firmware leaves them on QEMU:
//!   version 0x14 with 6 LVT entries, the APIC enabled with spurious vector
//!   0xff, LINT0 and LINT1 set up, the other LVT entries masked. Disabling
//!   the APIC masks every LVT entry, and they then stay masked.
//! - The timer counts down from the initial count, one count per nanosecond
//!   with the divide configuration 1. In one-shot mode it sends the vector of
//!   its LVT entry once and stays at 0; in periodic mode it reloads and sends
//!   the vector each time. A masked entry sends nothing. Writing 0 to the
//!   initial count stops the timer.
//! - A halted CPU wakes when the timer fires: time jumps there.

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
static RUNS: AtomicUsize = AtomicUsize::new(0);

extern "Rust" fn entry(vector: u8) {
    assert_eq!(vector, VECTOR);
    RUNS.fetch_add(1, Ordering::SeqCst);
}

fn runs() -> usize {
    RUNS.load(Ordering::SeqCst)
}

fn main() {
    unsafe { utils::prepare_paging() };
    irq::register_entry(entry);

    assert_eq!(read(ID), 0, "CPU 0");
    assert_eq!(read(VERSION), 0x0005_0014);
    assert_eq!(read(SVR), 0xff | SVR_ENABLE);
    for lvt in [0x320, 0x330, 0x340, 0x370] {
        assert_eq!(read(lvt), LVT_MASKED);
    }
    assert_eq!((read(0x350), read(0x360)), (0x8700, 0x8400), "LINT0 and LINT1");
    assert_eq!((read(INITIAL_COUNT), read(CURRENT_COUNT), read(DIVIDE)), (0, 0, 0));
    assert_eq!(read(0x40), 0, "a reserved register");

    // Software-disabled: every LVT entry is masked and cannot be unmasked.
    write(SVR, 0xff);
    assert_eq!((read(0x350), read(0x360)), (0x8700 | LVT_MASKED, 0x8400 | LVT_MASKED));
    write(LVT_TIMER, VECTOR.into());
    assert_eq!(read(LVT_TIMER), u32::from(VECTOR) | LVT_MASKED);
    write(SVR, 0xff | SVR_ENABLE);
    assert_eq!(read(SVR), 0xff | SVR_ENABLE);
    write(LVT_TIMER, VECTOR.into());
    assert_eq!(read(LVT_TIMER), VECTOR.into());
    write(DIVIDE, DIVIDE_BY_1);

    // One-shot: a millisecond from now.
    write(INITIAL_COUNT, 1_000_000);
    let count = read(CURRENT_COUNT);
    assert!(0 < count && count <= 1_000_000);
    assert_eq!(runs(), 0);
    irq::halt();
    assert_eq!(runs(), 1);
    assert_eq!(read(CURRENT_COUNT), 0, "stays at 0");
    assert_eq!(read(INITIAL_COUNT), 1_000_000);

    // Periodic: again and again.
    write(LVT_TIMER, u32::from(VECTOR) | LVT_PERIODIC);
    write(INITIAL_COUNT, 1_000_000);
    irq::halt();
    irq::halt();
    assert_eq!(runs(), 3);
    assert!(read(CURRENT_COUNT) <= 1_000_000);
    write(INITIAL_COUNT, 0);
    assert_eq!(read(CURRENT_COUNT), 0);

    // Masked: the count runs out, and nothing is sent.
    write(LVT_TIMER, u32::from(VECTOR) | LVT_MASKED);
    write(INITIAL_COUNT, 1000);
    while read(CURRENT_COUNT) != 0 {
        spin_loop();
    }
    assert!(!requested(VECTOR));
    assert_eq!(runs(), 3);
}
