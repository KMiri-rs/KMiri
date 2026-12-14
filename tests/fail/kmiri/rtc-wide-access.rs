//@compile-flags: -Zkmiri-toml=dev/test_utils/rtc.toml

//! The real-time clock's registers are one byte wide.

#[path = "../../../dev/test_utils/rtc.rs"]
mod rtc;

use rtc::*;

fn main() {
    unsafe { kern_miri_port_read(0x70, 2) }; //~ ERROR: its registers are one byte
}
