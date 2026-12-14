//@compile-flags: -Zkmiri-toml=dev/test_utils/user-view.toml -Zmiri-permissive-provenance

//! A reference of the kernel to user memory (see user-view) used while another
//! address space is current: natively it would reach that address space's
//! memory. KMiri reports it as not supported.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/user_view.rs"]
mod user_view;

use user_view::*;
use utils::at;

fn main() {
    unsafe {
        user_spaces();
        fill(A, 0xc00, 0x400, 0);
        fill(B, 0, 0x400, 0);
        let buf: &[u8] = std::slice::from_raw_parts(at(U + 0xc00), 0x800);
        switch_to(true);
        let _v = buf[0x10]; //~ ERROR: is used while the page table at
    }
}
