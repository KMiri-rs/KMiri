//@compile-flags: -Zkmiri-toml=dev/test_utils/hpet.toml -Zmiri-permissive-provenance

//! The HPET of `[hpet]` (at 0xfed0_0000), as QEMU's:
//!
//! - The capabilities say: 3 timers, a 64-bit counter, legacy replacement
//!   routing, and a period of 10 ns. The ACPI tables have an HPET table with
//!   the same block ID and the address.
//! - The main counter holds its value while the HPET is disabled, when it can
//!   be written, and counts at 100 MHz while it is enabled.
//! - A timer with its interrupt enabled asserts its I/O APIC pin when the
//!   counter reaches its comparator (at once if the comparator is already
//!   behind): once in one-shot mode, and each period in periodic mode, where
//!   the comparator moves on by the period.
//! - With legacy replacement routing, timer 0 asserts pin 2 whatever its
//!   route.
//! - A halted CPU wakes when a timer fires: time jumps there.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/hpet.rs"]
mod hpet;
#[path = "../../../dev/test_utils/ioapic_route.rs"]
mod ioapic_route;

use std::hint::spin_loop;
use std::sync::atomic::{AtomicUsize, Ordering};

use hpet::*;
use ioapic_route::ioapic_route;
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

/// The HPET table of the ACPI tables: its block ID and address.
fn acpi_hpet() -> (u32, u64) {
    let bytes = |paddr: usize, len: usize| unsafe {
        std::slice::from_raw_parts(at(LINEAR + paddr), len)
    };
    let u64_at = |paddr: usize| u64::from_le_bytes(bytes(paddr, 8).try_into().unwrap());
    let xsdt = u64_at(unsafe { kern_miri_acpi_rsdp() } + 24) as usize;
    let len = u32::from_le_bytes(bytes(xsdt + 4, 4).try_into().unwrap()) as usize;
    let table = (36..len)
        .step_by(8)
        .map(|at| u64_at(xsdt + at) as usize)
        .find(|&table| bytes(table, 4) == b"HPET")
        .expect("an HPET table");
    (u32::from_le_bytes(bytes(table + 36, 4).try_into().unwrap()), u64_at(table + 44))
}

fn main() {
    unsafe { prepare_paging() };
    irq::register_entry(entry);

    assert_eq!(read(CAPABILITIES), 10_000_000 << 32 | 0x8086_a201);
    assert_eq!((read32(CAPABILITIES), read32(CAPABILITIES + 4)), (0x8086_a201, 10_000_000));
    assert_eq!(acpi_hpet(), (0x8086_a201, HPET as u64));
    for n in 0..3 {
        assert_eq!((read(timer(n).0), read(timer(n).1)), (TN_RESET, u64::MAX));
    }
    assert_eq!(read(timer(3).0), 0, "no fourth timer");

    // Disabled: the counter stands still and can be written.
    assert_eq!((read(CONFIG), read(COUNTER)), (0, 0));
    write(COUNTER, 1000);
    for _ in 0..10 {
        spin_loop();
    }
    assert_eq!(read(COUNTER), 1000);
    write(COUNTER, 0);

    // Enabled: it counts.
    write(CONFIG, ENABLE);
    let (first, second) = (read(COUNTER), read(COUNTER));
    assert!(first <= second);

    // One-shot: timer 0 on pin 2, a millisecond (100 000 ticks) from now.
    ioapic_route(2, VECTOR);
    let (config, comparator) = timer(0);
    let deadline = read(COUNTER) + 100_000;
    write(comparator, deadline);
    write(config, TN_ENABLE | route(2));
    assert_eq!(read(config), TN_RESET | TN_ENABLE | route(2));
    irq::halt();
    assert_eq!(runs(), 1);
    assert!(read(COUNTER) >= deadline);
    assert_eq!(read(comparator), deadline);

    // A timer whose comparator is behind the counter when its interrupt is
    // enabled fires at once.
    write(config, route(2));
    // Interrupts stay off until the halt turns them on: taken before the
    // halt, the interrupt would leave it without one to end it.
    irq::disable();
    write(config, TN_ENABLE | route(2));
    irq::halt();
    assert_eq!(runs(), 2);
    assert!(read(COUNTER) < deadline + 100_000);
    write(config, route(2));

    // Periodic: every millisecond; the first write sets the comparator, the
    // second one the period.
    write(config, TN_PERIODIC | TN_SETVAL | route(2));
    let start = read(COUNTER) + 100_000;
    write(comparator, start);
    write(comparator, 100_000);
    write(config, TN_ENABLE | TN_PERIODIC | route(2));
    irq::halt();
    irq::halt();
    assert_eq!(runs(), 4);
    assert_eq!(read(comparator), start + 2 * 100_000);
    write(config, route(2));

    // Legacy replacement routing: timer 0 asserts pin 2, not pin 20.
    write(CONFIG, ENABLE | LEGACY);
    write(comparator, read(COUNTER) + 100_000);
    write(config, TN_ENABLE | route(20));
    irq::halt();
    assert_eq!(runs(), 5);
    write(config, 0);

    // Disabled again: the counter stops where it is.
    write(CONFIG, 0);
    let stopped = read(COUNTER);
    for _ in 0..10 {
        spin_loop();
    }
    assert_eq!(read(COUNTER), stopped);
}
