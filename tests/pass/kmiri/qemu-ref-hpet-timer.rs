//@compile-flags: -Zkmiri-toml=dev/test_utils/qemu-ref-timers.toml -Zmiri-permissive-provenance

//! The HPET while it runs: the rate of its counter, and how many interrupts
//! timer 0 sends in a stretch of time in periodic and one-shot mode, with a
//! comparator that is already behind the counter, without its interrupt
//! enabled, and with legacy replacement routing.
//!
//! The same measurements as `dev/qemu-reference/hpet-timer/hpet-timer_guest.c`
//! makes on QEMU; the expected output is what that guest printed there. The
//! guest watches channel 2 of the PIT for the end of a stretch; here the local
//! APIC timer interrupts after the same time, so that the CPU can halt in
//! between.

#[path = "../../../dev/test_utils/qemu_ref.rs"]
mod qemu_ref;
#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use qemu_ref::*;

const LAPIC: usize = 0xfee0_0000;
const HPET: usize = 0xfed0_0000;
const CONFIG: usize = 0x010;
const COUNTER: usize = 0x0f0;
const T0_CONFIG: usize = 0x100;
const T0_COMPARATOR: usize = 0x108;
const ENABLE: u32 = 1;
const LEGACY: u32 = 2;
const TN_ENABLE: u32 = 1 << 2;
const TN_PERIODIC: u32 = 1 << 3;
const TN_SETVAL: u32 = 1 << 6;
const VECTOR: u8 = 0x30;
const ALARM: u8 = 0x31;

static COUNT: AtomicU32 = AtomicU32::new(0);
static OVER: AtomicBool = AtomicBool::new(false);

extern "Rust" fn entry(vector: u8) {
    match vector {
        VECTOR => drop(COUNT.fetch_add(1, Ordering::SeqCst)),
        ALARM => OVER.store(true, Ordering::SeqCst),
        _ => panic!("vector {vector}"),
    }
}

fn wr(reg: usize, value: u32) {
    wr32(HPET + reg, value)
}

fn rd(reg: usize) -> u32 {
    rd32(HPET + reg)
}

/// Starts a stretch of `span` ticks of the PIT (1/1193182 s each).
fn start(span: u64) {
    COUNT.store(0, Ordering::SeqCst);
    OVER.store(false, Ordering::SeqCst);
    wr32(LAPIC + 0x380, 0);
    wr32(LAPIC + 0x3e0, 0xb);
    wr32(LAPIC + 0x320, ALARM.into());
    wr32(LAPIC + 0x380, (span * 1_000_000_000 / 1_193_182) as u32);
}

/// Waits for the end of the stretch; the interrupts of timer 0 in it.
fn finish() -> u32 {
    irq::enable();
    while !OVER.load(Ordering::SeqCst) {
        irq::halt();
    }
    irq::disable();
    COUNT.load(Ordering::SeqCst)
}

/// The interrupts in `span` ticks of the PIT after timer 0 is set up: routed
/// to I/O APIC pin `route`, with a comparator `delta` counts from now (behind
/// the counter if negative) and, if `period` is not 0, periodic with that
/// period; its interrupt enabled or not.
fn count(general: u32, route: u32, delta: i32, period: u32, enable: u32, span: u64) -> u32 {
    irq::disable();
    wr(T0_CONFIG, 0);
    wr(CONFIG, general);
    let mut config = route << 9;
    // As a one-shot timer, both halves of the comparator can be written.
    wr(T0_CONFIG, config);
    wr(T0_COMPARATOR + 4, 0);
    wr(T0_COMPARATOR, rd(COUNTER).wrapping_add_signed(delta));
    if period != 0 {
        // With "value set", the next write is the comparator again; the one
        // after it is the period.
        wr(T0_CONFIG, config | TN_PERIODIC | TN_SETVAL);
        wr(T0_COMPARATOR, rd(COUNTER).wrapping_add_signed(delta));
        wr(T0_COMPARATOR, period);
        config |= TN_PERIODIC;
    }
    start(span);
    wr(T0_CONFIG, config | enable);
    let count = finish();
    wr(T0_CONFIG, 0);
    count
}

fn main() {
    map_devices();
    irq::register_entry(entry);
    wr32(LAPIC + 0x80, 0);
    wr32(LAPIC + 0xf0, 0x1ff);
    ioapic_route(20, VECTOR);

    // The counter starts at 0 and counts 100 000 a millisecond: about a
    // million in 10 ms (11932 ticks of the PIT), printed in units of 10 000.
    wr(COUNTER, 0);
    wr(COUNTER + 4, 0);
    wr(CONFIG, ENABLE);
    start(11932);
    let before = rd(COUNTER);
    finish();
    line("counter.in-10ms", (rd(COUNTER) - before + 5000) / 10000);

    // Periodic, every millisecond from one millisecond on; 10.5 ms.
    line("periodic.1ms.in-10.5ms", count(ENABLE, 20, 100_000, 100_000, TN_ENABLE, 12529));
    // Once, after 2 ms; 5 ms.
    line("one-shot.2ms.in-5ms", count(ENABLE, 20, 200_000, 0, TN_ENABLE, 5966));
    // The comparator is behind the counter: the timer fires at once.
    line("one-shot.behind.in-1ms", count(ENABLE, 20, -1000, 0, TN_ENABLE, 1193));
    // Its interrupt is not enabled: nothing.
    line("one-shot.not-enabled.in-5ms", count(ENABLE, 20, 200_000, 0, 0, 5966));
    // Legacy replacement routing: timer 0 has pin 2, whatever its route.
    ioapic_write(0x10 + 2 * 20, 0x10000);
    ioapic_route(2, VECTOR);
    line(
        "legacy.periodic.1ms.in-5.5ms",
        count(ENABLE | LEGACY, 20, 100_000, 100_000, TN_ENABLE, 6563),
    );
    wr(CONFIG, 0);
    eprintln!("done");
}
