//@compile-flags: -Zkmiri-toml=dev/test_utils/user-view.toml -Zmiri-permissive-provenance

//! A reference of the kernel to user memory (see user-view) reaches the frames
//! it was made over. Natively it reaches what the page table maps when it is
//! used: once a page is mapped to another frame, KMiri reports a use of the
//! reference there as not supported.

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
        map(1, E);
        // The first page is still the same frame.
        let _v = buf[0x10];
        let _v = buf[0x500]; //~ ERROR: the page table changed under a reference of the kernel to user memory
    }
}
