//@compile-flags: -Zkmiri-toml=dev/test_utils/user-view.toml -Zmiri-permissive-provenance

//! A user buffer across a page boundary whose frames follow each other in one
//! block of the page allocator (one pool) gets no user view (see user-view):
//! the access is checked in the pool, and a reference made before it stays
//! usable.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/user_view.rs"]
mod user_view;

use user_view::*;
use utils::at;

fn main() {
    unsafe {
        user_spaces();
        map(0, F);
        map(1, F + 0x1000);
        fill(F, 0xc00, 0x800, 0);
        let one: &[u8] = std::slice::from_raw_parts(at(U + 0xc00), 0x10);
        let both: &[u8] = std::slice::from_raw_parts(at(U + 0xc00), 0x800);
        assert!(both.iter().enumerate().all(|(i, &b)| b == i as u8));
        assert_eq!(one[0], 0);
        return_to_user();
        assert_eq!(one[0xf], 0xf);
    }
}
