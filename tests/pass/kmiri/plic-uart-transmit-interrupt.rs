//@compile-flags: -Zkmiri-toml=dev/test_utils/plic-uart.toml -Zmiri-permissive-provenance
//! The 16550 UART's "transmit holding register empty" interrupt reaches the
//! CPU through the PLIC as the external interrupt (vector 11). The handler
//! claims the source, reads IIR, which acknowledges the UART's interrupt, and
//! completes the source. Sending a byte raises it again, and the PLIC forwards
//! it only above the threshold.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::ptr::{read_volatile, write_volatile};
use std::sync::atomic::{AtomicUsize, Ordering};

const UART: usize = 0x100_0000;
const THR: usize = UART;
const IER: usize = UART + 1;
const IIR: usize = UART + 2;
const IER_THRI: u8 = 0x02;

const PLIC: usize = 0xc00_0000;
const PENDING: usize = PLIC + 0x1000;
const ENABLE: usize = PLIC + 0x2000;
const THRESHOLD: usize = PLIC + 0x20_0000;
const CLAIM: usize = PLIC + 0x20_0004;
const SOURCE: u32 = 10;
const EXTERNAL: u8 = 11;

static ENTRIES: AtomicUsize = AtomicUsize::new(0);

fn read8(addr: usize) -> u8 {
    unsafe { read_volatile(addr as *const u8) }
}
fn write8(addr: usize, value: u8) {
    unsafe { write_volatile(addr as *mut u8, value) }
}
fn read32(addr: usize) -> u32 {
    unsafe { read_volatile(addr as *const u32) }
}
fn write32(addr: usize, value: u32) {
    unsafe { write_volatile(addr as *mut u32, value) }
}

extern "Rust" fn handler(vector: u8) {
    assert_eq!(vector, EXTERNAL);
    assert_eq!(read32(CLAIM), SOURCE);
    // Claimed: the PLIC no longer shows it pending, and does not forward it
    // again until it is completed.
    assert_eq!(read32(PENDING) & (1 << SOURCE), 0);
    assert_eq!(read32(CLAIM), 0);
    // IIR reports the transmit interrupt once; reading it acknowledges it.
    assert_eq!(read8(IIR) & 0x0f, 0x02);
    assert_eq!(read8(IIR) & 0x0f, 0x01);
    write32(CLAIM, SOURCE);
    ENTRIES.fetch_add(1, Ordering::SeqCst);
}

fn spin() {
    for _ in 0..100 {
        std::hint::black_box(());
    }
}

fn main() {
    irq::register_entry(handler);
    write32(PLIC + 4 * SOURCE as usize, 1);
    write32(ENABLE, 1 << SOURCE);
    // The UART has not enabled its interrupt: nothing to claim.
    assert_eq!(read32(CLAIM), 0);
    // Enabling it while the transmit register is empty raises it.
    write8(IER, IER_THRI);
    assert_eq!(read32(PENDING) & (1 << SOURCE), 1 << SOURCE);
    irq::enable();
    while ENTRIES.load(Ordering::SeqCst) < 1 {
        spin();
    }

    // A sent byte empties the register again.
    irq::disable();
    write8(THR, b'.');
    irq::enable();
    while ENTRIES.load(Ordering::SeqCst) < 2 {
        spin();
    }

    // A threshold at the source's priority holds it back, pending.
    write32(THRESHOLD, 1);
    write8(THR, b'\n');
    spin();
    assert_eq!(ENTRIES.load(Ordering::SeqCst), 2);
    assert_eq!(read32(PENDING) & (1 << SOURCE), 1 << SOURCE);
    write32(THRESHOLD, 0);
    while ENTRIES.load(Ordering::SeqCst) < 3 {
        spin();
    }
}
