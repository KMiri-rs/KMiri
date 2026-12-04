//@compile-flags: -Zkmiri-toml=dev/test_utils/uart16550-input.toml -Zmiri-permissive-provenance
//! The 16550 UART receives the input entries of the config, polled through
//! LSR: one byte at a time in RBR without the FIFO, up to the trigger level
//! with it. An entry with `after` arrives once the UART has sent that text.

use std::ptr::{read_volatile, write_volatile};

const UART: usize = 0x100_0000;
const RBR: usize = UART;
const THR: usize = UART;
const IIR: usize = UART + 2;
const FCR: usize = UART + 2;
const MCR: usize = UART + 4;
const LSR: usize = UART + 5;
const MSR: usize = UART + 6;
const LSR_DATA_READY: u8 = 0x01;

fn read8(addr: usize) -> u8 {
    unsafe { read_volatile(addr as *const u8) }
}
fn write8(addr: usize, value: u8) {
    unsafe { write_volatile(addr as *mut u8, value) }
}

fn main() {
    // QEMU's reset values; "a" is already in RBR.
    assert_eq!(read8(MCR), 0x08);
    assert_eq!(read8(MSR), 0xb0);
    assert_eq!(read8(LSR), 0x61);
    assert_eq!(read8(IIR), 0x01);

    // Without the FIFO, RBR holds one byte; reading it lets the next one in.
    assert_eq!(read8(RBR), b'a');
    assert_eq!(read8(LSR), 0x61);
    assert_eq!(read8(RBR), b'b');
    assert_eq!(read8(LSR), 0x60);
    // RBR keeps the last byte.
    assert_eq!(read8(RBR), b'b');

    // FIFO on, trigger level 8.
    write8(FCR, 0x81);
    assert_eq!(read8(IIR), 0xc1);
    assert_eq!(read8(LSR), 0x60);

    // The prompt lets the next entry arrive.
    write8(THR, b'>');
    assert_eq!(read8(LSR), 0x60);
    write8(THR, b' ');
    let mut received = Vec::new();
    while read8(LSR) & LSR_DATA_READY != 0 {
        received.push(read8(RBR));
    }
    assert_eq!(received, b"0123456789abcdefghij");
    // An empty FIFO reads 0.
    assert_eq!(read8(RBR), 0);
    write8(THR, b'\n');
}
