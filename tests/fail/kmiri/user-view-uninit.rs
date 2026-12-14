//@compile-flags: -Zkmiri-toml=dev/test_utils/user-view.toml -Zmiri-permissive-provenance

//! A user view (see user-view) holds what its frames held, including which
//! bytes were never written.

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
        // The second page has 0x3ff written bytes, not 0x400.
        fill(B, 0, 0x3ff, 0);
        let buf: &[u8] = std::slice::from_raw_parts(at(U + 0xc00), 0x800);
        let _v = buf[0x7fe];
        let _v = buf[0x7ff]; //~ ERROR: uninitialized
    }
}
