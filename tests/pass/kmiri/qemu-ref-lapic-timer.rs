//@compile-flags: -Zkmiri-toml=dev/test_utils/qemu-ref-timers.toml -Zmiri-permissive-provenance

//! The local APIC timer: how many interrupts it sends in a stretch of time,
//! in periodic and one-shot mode, with several divide configurations, masked,
//! and stopped.
//!
//! The same measurements as `dev/qemu-reference/lapic-timer/lapic-timer_guest.c`
//! makes on QEMU; the expected output is what that guest printed there. The
//! guest watches channel 2 of the PIT for the end of a stretch; here channel
//! 0 of the PIT interrupts after the same number of ticks, so that the CPU
//! can halt in between.

#[path = "../../../dev/test_utils/qemu_ref.rs"]
mod qemu_ref;
#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use qemu_ref::*;

const LAPIC: usize = 0xfee0_0000;
const VECTOR: u8 = 0x30;
const ALARM: u8 = 0x31;
const PERIODIC: u32 = 1 << 17;
const MASKED: u32 = 1 << 16;

static COUNT: AtomicU32 = AtomicU32::new(0);
static OVER: AtomicBool = AtomicBool::new(false);

extern "Rust" fn entry(vector: u8) {
    match vector {
        VECTOR => drop(COUNT.fetch_add(1, Ordering::SeqCst)),
        ALARM => OVER.store(true, Ordering::SeqCst),
        _ => panic!("vector {vector}"),
    }
}

/// Starts a stretch of `span` ticks of the PIT (838 ns each).
fn start(span: u16) {
    COUNT.store(0, Ordering::SeqCst);
    OVER.store(false, Ordering::SeqCst);
    let [low, high] = span.to_le_bytes();
    outb(0x43, 0x30);
    outb(0x40, low);
    outb(0x40, high);
}

/// Waits for the end of the stretch; the interrupts of the timer in it.
fn finish() -> u32 {
    irq::enable();
    while !OVER.load(Ordering::SeqCst) {
        irq::halt();
    }
    irq::disable();
    COUNT.load(Ordering::SeqCst)
}

/// The interrupts in `span` ticks of the PIT after the timer is started with
/// `lvt`, the divide configuration `divide` and `initial`.
fn count(lvt: u32, divide: u32, initial: u32, span: u16) -> u32 {
    irq::disable();
    wr32(LAPIC + 0x380, 0);
    wr32(LAPIC + 0x3e0, divide);
    wr32(LAPIC + 0x320, lvt);
    start(span);
    wr32(LAPIC + 0x380, initial);
    finish()
}

fn main() {
    map_devices();
    irq::register_entry(entry);
    wr32(LAPIC + 0x80, 0);
    wr32(LAPIC + 0xf0, 0x1ff);
    ioapic_route(2, ALARM);
    let vector = u32::from(VECTOR);

    // A period of 1 000 001 ns; 10.5 ms.
    line("periodic.1ms.in-10.5ms", count(vector | PERIODIC, 0xb, 1_000_000, 12529));
    // Divided by 16: a period of 1 600 016 ns; 20 ms.
    line("periodic.div16.in-20ms", count(vector | PERIODIC, 0x3, 100_000, 23864));
    // Divided by 128: a period of 1 280 128 ns; 10.5 ms.
    line("periodic.div128.in-10.5ms", count(vector | PERIODIC, 0xa, 10_000, 12529));
    // Once, after 2 ms; 5 ms. Then the count stays at 0.
    line("one-shot.2ms.in-5ms", count(vector, 0xb, 2_000_000, 5966));
    line("one-shot.current-after", rd32(LAPIC + 0x390));
    // A masked entry sends nothing; the timer still runs and reloads.
    line("masked.periodic.in-5ms", count(vector | PERIODIC | MASKED, 0xb, 1_000_000, 5966));
    // Writing 0 to the initial count stops the timer.
    count(vector | PERIODIC, 0xb, 1_000_000, 2983);
    wr32(LAPIC + 0x380, 0);
    start(5966);
    line("stopped.in-5ms", finish());
    line("stopped.current", rd32(LAPIC + 0x390));
    eprintln!("done");
}
