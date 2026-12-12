//@compile-flags: -Zkmiri-toml=dev/test_utils/pit.toml -Zmiri-permissive-provenance

//! The PIT of `[pit]` (ports 0x40 to 0x43 and 0x61), as QEMU's:
//!
//! - It starts as SeaBIOS leaves it: channel 0 a rate generator (mode 2)
//!   with a count of 65536, channels 1 and 2 in mode 3. The MADT says that
//!   ISA IRQ 0 is global system interrupt 2.
//! - Rate generator (mode 2), as Asterinas uses it to measure the TSC: with
//!   a count of 1193 channel 0 asserts pin 2 of the I/O APIC every 1193
//!   ticks of 1/1193182 s. A halted CPU wakes: time jumps there.
//! - Interrupt on terminal count (mode 0): one interrupt, after the count.
//! - Square wave (mode 3): the pin is asserted when the count is loaded and
//!   at the start of each period, and again half a period after each.
//! - The counter can be latched and read, and the status byte tells the
//!   output, the access and the mode.
//! - Channel 2 behind port 0x61, as Linux uses it to measure the TSC: gate
//!   high, mode 0, and the output (bit 5) rises when the count is reached.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/pit.rs"]
mod pit;
#[path = "../../../dev/test_utils/ioapic_route.rs"]
mod ioapic_route;

use std::hint::spin_loop;
use std::sync::atomic::{AtomicUsize, Ordering};

use ioapic_route::ioapic_route;
use pit::*;
use utils::*;

unsafe extern "Rust" {
    fn kern_miri_acpi_rsdp() -> usize;
}

const VECTOR: u8 = 0x30;
static RUNS: AtomicUsize = AtomicUsize::new(0);

extern "Rust" fn entry(vector: u8) {
    assert_eq!(vector, VECTOR);
    RUNS.fetch_add(1, Ordering::SeqCst);
}

fn runs() -> usize {
    RUNS.load(Ordering::SeqCst)
}

/// The global system interrupt that the MADT gives for ISA IRQ `irq` in an
/// interrupt source override, if it has one.
fn madt_override(irq: u8) -> Option<u32> {
    let bytes = |paddr: usize, len: usize| unsafe {
        std::slice::from_raw_parts(at(LINEAR + paddr), len)
    };
    let u32_at = |paddr: usize| u32::from_le_bytes(bytes(paddr, 4).try_into().unwrap());
    let u64_at = |paddr: usize| u64::from_le_bytes(bytes(paddr, 8).try_into().unwrap());
    let xsdt = u64_at(unsafe { kern_miri_acpi_rsdp() } + 24) as usize;
    let madt = (36..u32_at(xsdt + 4) as usize)
        .step_by(8)
        .map(|at| u64_at(xsdt + at) as usize)
        .find(|&table| bytes(table, 4) == b"APIC")
        .expect("a MADT");
    let end = madt + u32_at(madt + 4) as usize;
    let mut entry = madt + 44;
    while entry < end {
        let (kind, len) = (bytes(entry, 1)[0], bytes(entry + 1, 1)[0]);
        if kind == 2 && bytes(entry + 3, 1)[0] == irq {
            return Some(u32_at(entry + 4));
        }
        entry += usize::from(len);
    }
    None
}

/// A tick of the PIT's clock, in nanoseconds, rounded down.
const TICK: u64 = 838;

fn main() {
    unsafe { prepare_paging() };
    irq::register_entry(entry);

    // As SeaBIOS leaves it. The output of channel 2's square wave is high in
    // the first half of its period.
    assert_eq!(status(0) & 0x7f, 3 << 4 | 2 << 1);
    assert_eq!(status(1) & 0x7f, 3 << 1);
    assert_eq!(status(2), 0x80 | 3 << 1);
    // (Until the first tick the counter reads 0, for 65536.)
    while tsc() < 2 * TICK {
        spin_loop();
    }
    let (first, second) = (counter(0), counter(0));
    assert!(first >= second && second > 0xff00, "counts down from 65536: {first} {second}");
    assert_eq!(inb(CONTROL), 0);
    assert_eq!(madt_override(0), Some(2));
    assert_eq!(madt_override(1), None);

    // Rate generator at 1000 Hz. Each period is 1193 ticks: 999 847 ns.
    ioapic_route(2, VECTOR);
    program(0, 2, 1193);
    irq::halt();
    let start = tsc();
    assert_eq!(runs(), 1);
    irq::halt();
    let period = tsc() - start;
    assert_eq!(runs(), 2);
    assert!((999_847 - TICK..999_847 + TICK).contains(&period), "{period}");
    assert!((1..=1193).contains(&counter(0)));
    assert_eq!(status(0) & 0x7f, 3 << 4 | 2 << 1);

    // Interrupt on terminal count: once, 1000 ticks (838 095 ns) after the
    // load, when the output rises.
    program(0, 0, 1000);
    let start = tsc();
    assert_eq!(status(0), 3 << 4);
    irq::halt();
    let waited = tsc() - start;
    assert_eq!(runs(), 3);
    assert!((838_095 - TICK..838_095 + 2 * TICK).contains(&waited), "{waited}");
    assert_eq!(status(0), 0x80 | 3 << 4);
    // The counter goes on below 0.
    while tsc() - start < 838_095 + 3 * TICK {
        spin_loop();
    }
    assert!(counter(0) > 0xff00);

    // Square wave with a period of 2000 ticks: asserted at the load, and
    // every 1000 ticks after it.
    program(0, 3, 2000);
    let start = tsc();
    for _ in 0..10 {
        spin_loop();
    }
    assert_eq!(runs(), 4);
    irq::halt();
    irq::halt();
    let waited = tsc() - start;
    assert_eq!(runs(), 6);
    assert!((2 * 838_095 - TICK..2 * 838_095 + 2 * TICK).contains(&waited), "{waited}");

    // The low byte alone, then the high byte alone.
    outb(CONTROL, 1 << 4 | 2 << 1);
    outb(0x40, 200);
    assert_eq!(status(0) & 0x7f, 1 << 4 | 2 << 1);
    assert!((1..=200).contains(&inb(0x40)));
    outb(CONTROL, 2 << 4 | 2 << 1);
    outb(0x40, 0x10);
    assert!((0..=0x10).contains(&inb(0x40)));
    // A last interrupt from channel 0, one tick from now.
    let before = runs();
    program(0, 0, 1);
    irq::halt();
    assert_eq!(runs(), before + 1);

    // Channel 2: the gate is low and the speaker off; bit 4 changes with
    // every read.
    let (first, second) = (inb(SPEAKER), inb(SPEAKER));
    assert_eq!(first & 0x03, 0);
    assert_eq!((first ^ second) & 0x10, 0x10);
    // Gate high, speaker off, then a count of 100 ticks in mode 0: the
    // output is low until the count is reached.
    outb(SPEAKER, 0x01);
    program(2, 0, 100);
    let start = tsc();
    assert_eq!(inb(SPEAKER) & 0x23, 0x01);
    while inb(SPEAKER) & 0x20 == 0 {
        spin_loop();
    }
    assert!(tsc() - start >= 99 * TICK);
    assert_eq!(status(2), 0x80 | 3 << 4);
    // A square wave: high for the first half of its period, then low. A
    // rising gate restarts it.
    program(2, 3, 200);
    assert_eq!(inb(SPEAKER) & 0x20, 0x20);
    while inb(SPEAKER) & 0x20 != 0 {
        spin_loop();
    }
    outb(SPEAKER, 0x02);
    assert_eq!(inb(SPEAKER) & 0x23, 0x02);
    outb(SPEAKER, 0x03);
    assert_eq!(inb(SPEAKER) & 0x23, 0x23);
    assert_eq!(runs(), before + 1, "channel 2 has no interrupt");
}
