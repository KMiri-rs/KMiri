//@compile-flags: -Zkmiri-toml=dev/test_utils/plic-uart-input-delay.toml -Zmiri-permissive-provenance
//! Input with a `delay` arrives that many `mtime` ticks after the UART sent
//! its `after` text, not before. A CPU halted until then is woken by the
//! receive interrupt: time jumps to the arrival, as it does to a timer.
//! Input without a delay arrives as soon as its `after` text is sent.

#[path = "../../../dev/test_utils/clint.rs"]
mod clint;
#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::ptr::{read_volatile, write_volatile};
use std::sync::atomic::{AtomicU8, Ordering};

const UART: usize = 0x100_0000;
const RBR: usize = UART;
const THR: usize = UART;
const IER: usize = UART + 1;
const LSR: usize = UART + 5;
const IER_RDI: u8 = 0x01;
const LSR_DATA_READY: u8 = 0x01;

const PLIC: usize = 0xc00_0000;
const ENABLE: usize = PLIC + 0x2000;
const CLAIM: usize = PLIC + 0x20_0004;
const SOURCE: u32 = 10;
const EXTERNAL: u8 = 11;

const DELAY: u64 = 1_000_000;

static RECEIVED: AtomicU8 = AtomicU8::new(0);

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
    RECEIVED.store(read8(RBR), Ordering::SeqCst);
    write32(CLAIM, SOURCE);
}

fn main() {
    irq::register_entry(handler);
    // As the machine starts the timer interrupt is pending.
    clint::set_mtimecmp(0, u64::MAX);
    write32(PLIC + 4 * SOURCE as usize, 1);
    write32(ENABLE, 1 << SOURCE);
    write8(IER, IER_RDI);
    irq::enable();
    write8(THR, b'?');
    let sent = clint::mtime();
    // Not yet.
    assert_eq!(read8(LSR) & LSR_DATA_READY, 0);
    irq::halt();
    assert_eq!(RECEIVED.load(Ordering::SeqCst), b'x');
    assert!(clint::mtime() >= sent + DELAY);
    // Well within the delay: the jump went to the arrival, not past it.
    assert!(clint::mtime() < sent + DELAY + 1000);
    irq::disable();
    write8(IER, 0);
    write8(THR, b'!');
    assert_eq!(read8(LSR) & LSR_DATA_READY, LSR_DATA_READY);
    assert_eq!(read8(RBR), b'y');
    println!("ok");
}
