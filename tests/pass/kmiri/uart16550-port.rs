//@compile-flags: -Zkmiri-toml=dev/test_utils/uart16550-port.toml

//! A 16550 UART on the x86 port bus (`[[uart16550]] port_base`, COM1 at
//! 0x3f8): the same device as on the memory bus (see uart16550-console),
//! with register `n` at port `port_base + n`. The bytes a driver sends reach
//! standard output. A port next to its eight registers has no device.

unsafe extern "Rust" {
    fn kern_miri_port_read(port: u16, size: usize) -> u32;
    fn kern_miri_port_write(port: u16, size: usize, value: u32);
}

const COM1: u16 = 0x3f8;
const THR: u16 = 0;
const LCR: u16 = 3;
const LSR: u16 = 5;
const SCR: u16 = 7;
const LSR_THRE: u32 = 0x20;

fn read(reg: u16) -> u32 {
    unsafe { kern_miri_port_read(COM1 + reg, 1) }
}

fn write(reg: u16, value: u8) {
    unsafe { kern_miri_port_write(COM1 + reg, 1, value.into()) }
}

fn main() {
    // Divisor latch: DLL shadows THR while LCR.DLAB is set.
    write(LCR, 0x80);
    write(THR, 0x01);
    assert_eq!(read(THR), 0x01);
    write(LCR, 0x03);
    assert_eq!(read(LCR), 0x03);
    write(SCR, 0x5a);
    assert_eq!(read(SCR), 0x5a);
    for &byte in b"port uart ok\n" {
        while read(LSR) & LSR_THRE == 0 {}
        write(THR, byte);
    }
    assert_eq!(unsafe { kern_miri_port_read(COM1 + 8, 1) }, 0xff, "the floating bus");
}
