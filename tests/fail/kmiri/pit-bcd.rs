//@compile-flags: -Zkmiri-toml=dev/test_utils/pit.toml
//@error-in-other-file: to count in BCD

//! A control word that makes a channel count in BCD is reported: QEMU counts
//! in binary whatever the control word says, the chip does not.

#[path = "../../../dev/test_utils/pit.rs"]
mod pit;

use pit::*;

fn main() {
    outb(CONTROL, 3 << 4 | 2 << 1 | 1);
}
