//@compile-flags: -Zkmiri-toml=dev/test_utils/i8042.toml

//! The registers of the i8042 (see i8042-keyboard-mouse) are one byte wide; a
//! wider access is reported.

#[path = "../../../dev/test_utils/i8042.rs"]
mod i8042;

fn main() {
    unsafe { i8042::kern_miri_port_read(0x60, 2) }; //~ ERROR: its registers are one byte at ports 0x60 and 0x64
}
