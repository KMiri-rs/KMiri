//@compile-flags: -Zkmiri-toml=dev/test_utils/user-view.toml -Zmiri-permissive-provenance

//! A user view (see user-view) ends when the kernel returns to user mode: the
//! program may unmap or remap its memory from then on, so a reference of the
//! kernel to it is no longer valid.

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
        return_to_user();
        let _ = buf[0x500]; //~ ERROR: has been freed
    }
}
