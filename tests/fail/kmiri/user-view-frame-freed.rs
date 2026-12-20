//@compile-flags: -Zkmiri-toml=dev/test_utils/user-view.toml -Zmiri-permissive-provenance

//! A user view (see user-view) ends when one of its frames goes back to the
//! page allocator: a later use of a reference to it is a use-after-free.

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
        unmap(1);
        kern_miri_pool_died(phys(B, 0), 0x1000);
        let _ = buf[0x100]; //~ ERROR: has been freed
    }
}
