//@compile-flags: -Zkmiri-toml=dev/test_utils/uart16550-port.toml

//! The registers of a 16550 UART on the port bus (see uart16550-port) are one
//! byte wide; a wider access is reported.

unsafe extern "Rust" {
    fn kern_miri_port_read(port: u16, size: usize) -> u32;
}

fn main() {
    unsafe { kern_miri_port_read(0x3f8, 2) }; //~ ERROR: does not fit one register
}
