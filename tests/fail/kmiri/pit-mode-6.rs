//@compile-flags: -Zkmiri-toml=dev/test_utils/pit.toml
//@error-in-other-file: which the chip takes as mode 2

//! Mode number 6 is mode 2 on the chip but not on QEMU; KMiri reports it.

#[path = "../../../dev/test_utils/pit.rs"]
mod pit;

use pit::*;

fn main() {
    outb(CONTROL, 3 << 4 | 6 << 1);
}
