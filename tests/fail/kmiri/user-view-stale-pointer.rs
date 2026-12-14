//@compile-flags: -Zkmiri-toml=dev/test_utils/user-view.toml -Zmiri-permissive-provenance

//! A reference to one user page, made before a user view (see user-view) took
//! its frame, is to the frame's own allocation, which no longer holds what the
//! frame holds while the view lives. KMiri reports a use of it as not
//! supported.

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
        let one: &[u8] = std::slice::from_raw_parts(at(U + 0xc00), 0x10);
        let both: &[u8] = std::slice::from_raw_parts(at(U + 0xc00), 0x800);
        let _v = both[0x500];
        let _v = one[0]; //~ ERROR: through a pointer made before the user view
    }
}
