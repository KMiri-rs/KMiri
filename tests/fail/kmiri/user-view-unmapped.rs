//@compile-flags: -Zkmiri-toml=dev/test_utils/user-view.toml -Zmiri-permissive-provenance

//! A reference to a user range of which a page is not mapped is no user view
//! (see user-view): it stays a reference past the end of the frame of its
//! first page, as natively the kernel would fault on the missing page.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/user_view.rs"]
mod user_view;

use user_view::*;
use utils::at;

fn main() {
    unsafe {
        user_spaces();
        unmap(1);
        let _buf: &[u8] = std::slice::from_raw_parts(at(U + 0xc00), 0x800); //~ ERROR: dangling reference
    }
}
