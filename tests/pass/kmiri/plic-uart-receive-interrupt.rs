//@compile-flags: -Zkmiri-toml=dev/test_utils/plic-uart-input.toml -Zmiri-permissive-provenance
//! The 16550 UART's receive interrupts reach the CPU through the PLIC. With
//! the FIFO at trigger level 4, fourteen bytes raise "received data
//! available" three times, four bytes each, and then the character timeout
//! for the last two. Then the handler is entered once more and finds nothing
//! to do: the UART asserted its line again while the handler took the first
//! of the last two bytes, the source was claimed then, and the PLIC keeps
//! such an assertion until the source is completed, as QEMU's does.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::ptr::{read_volatile, write_volatile};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

const UART: usize = 0x100_0000;
const RBR: usize = UART;
const THR: usize = UART;
const IER: usize = UART + 1;
const IIR: usize = UART + 2;
const FCR: usize = UART + 2;
const LSR: usize = UART + 5;
const IER_RDI: u8 = 0x01;
const LSR_DATA_READY: u8 = 0x01;
const IIR_RDI: u8 = 0x04;
const IIR_TIMEOUT: u8 = 0x0c;
const IIR_NONE: u8 = 0x01;

const PLIC: usize = 0xc00_0000;
const ENABLE: usize = PLIC + 0x2000;
const CLAIM: usize = PLIC + 0x20_0004;
const SOURCE: u32 = 10;
const EXTERNAL: u8 = 11;

static RECEIVED: Mutex<Vec<u8>> = Mutex::new(Vec::new());
static IDS: Mutex<Vec<u8>> = Mutex::new(Vec::new());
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
    let iir = read8(IIR);
    // The FIFO bits are set.
    assert_eq!(iir & 0xc0, 0xc0);
    let id = iir & 0x0f;
    let mut received = RECEIVED.lock().unwrap();
    match id {
        // Exactly the trigger level is waiting.
        IIR_RDI =>
            for _ in 0..4 {
                received.push(read8(RBR));
            },
        IIR_TIMEOUT =>
            while read8(LSR) & LSR_DATA_READY != 0 {
                received.push(read8(RBR));
            },
        IIR_NONE => {}
        _ => panic!("unexpected IIR {iir:#x}"),
    }
    IDS.lock().unwrap().push(id);
    write32(CLAIM, SOURCE);
    ENTRIES.fetch_add(1, Ordering::SeqCst);
}

fn main() {
    irq::register_entry(handler);
    write32(PLIC + 4 * SOURCE as usize, 1);
    write32(ENABLE, 1 << SOURCE);
    // FIFO on and reset, trigger level 4; receive interrupt on.
    write8(FCR, 0x47);
    write8(IER, IER_RDI);
    irq::enable();
    // Nothing has arrived yet.
    assert_eq!(read8(LSR) & LSR_DATA_READY, 0);
    write8(THR, b'?');
    while ENTRIES.load(Ordering::SeqCst) < 5 {
        std::hint::black_box(());
    }
    for _ in 0..100 {
        std::hint::black_box(());
    }
    irq::disable();
    assert_eq!(*IDS.lock().unwrap(), [IIR_RDI, IIR_RDI, IIR_RDI, IIR_TIMEOUT, IIR_NONE]);
    assert_eq!(*RECEIVED.lock().unwrap(), b"hello, world!\n");
    // No more interrupts: the FIFO is empty.
    assert_eq!(read8(IIR), 0xc1);
}
