//@compile-flags: -Zkmiri-toml=dev/test_utils/pit.toml

//! The PIT's registers are one byte wide.

#[path = "../../../dev/test_utils/pit.rs"]
mod pit;

use pit::*;

fn main() {
    unsafe { kern_miri_port_read(0x40, 2) }; //~ ERROR: its registers are one byte
}
