//@compile-flags: -Zkmiri-toml=dev/test_utils/rtc-hpet.toml -Zmiri-permissive-provenance

//! The real-time clock and the HPET share pin 8 of the I/O APIC. While the
//! HPET has legacy replacement routing on, the pin is its timer 1's and the
//! clock's interrupts reach nothing, as on QEMU; when the routing ends, the
//! pin is asserted at once if the clock's line is still high (its register C
//! not yet read).

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/rtc.rs"]
mod rtc;
#[path = "../../../dev/test_utils/hpet.rs"]
mod hpet;
#[path = "../../../dev/test_utils/ioapic_route.rs"]
mod ioapic_route;

use std::sync::atomic::{AtomicUsize, Ordering};

use hpet::{CONFIG, COUNTER, ENABLE, LEGACY, TN_ENABLE, timer};
use ioapic_route::ioapic_route;
use rtc::{H24, IRQF, REG_B, REG_C, UF, UIE};
use utils::*;

const RTC_VECTOR: u8 = 0x38;
const HPET_VECTOR: u8 = 0x30;
static RTC_RUNS: AtomicUsize = AtomicUsize::new(0);
static HPET_RUNS: AtomicUsize = AtomicUsize::new(0);

extern "Rust" fn entry(vector: u8) {
    match vector {
        RTC_VECTOR => RTC_RUNS.fetch_add(1, Ordering::SeqCst),
        HPET_VECTOR => HPET_RUNS.fetch_add(1, Ordering::SeqCst),
        _ => panic!("vector {vector:#x}"),
    };
}

fn main() {
    unsafe { prepare_paging() };
    irq::register_entry(entry);
    ioapic_route(8, RTC_VECTOR);
    ioapic_route(2, HPET_VECTOR);

    // An update-ended interrupt on pin 8.
    rtc::write(REG_B, UIE | H24);
    irq::halt();
    assert_eq!(RTC_RUNS.load(Ordering::SeqCst), 1);
    rtc::read(REG_C);

    // Legacy replacement routing on; the HPET's timer 0, on pin 2, wakes the
    // CPU 1.5 s (150 000 000 ticks of 10 ns) later. The clock's update
    // between sets IRQF and UF, and comes on no pin.
    hpet::write(CONFIG, ENABLE | LEGACY);
    let (config, comparator) = timer(0);
    hpet::write(comparator, hpet::read(COUNTER) + 150_000_000);
    hpet::write(config, TN_ENABLE);
    irq::halt();
    assert_eq!((RTC_RUNS.load(Ordering::SeqCst), HPET_RUNS.load(Ordering::SeqCst)), (1, 1));
    hpet::write(config, 0);

    // The routing ends: the clock's line, still high, asserts pin 8 at once
    // (interrupts are on since the first halt), not at the clock's next
    // interrupt.
    hpet::write(CONFIG, ENABLE);
    assert_eq!(RTC_RUNS.load(Ordering::SeqCst), 2);
    assert_eq!(rtc::read(REG_C), IRQF | UF);
}
