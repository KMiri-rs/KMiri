//@compile-flags: -Zkmiri-toml=dev/test_utils/user-view.toml -Zmiri-permissive-provenance

//! A kernel makes a reference to a buffer a system call was given, `&[u8]`
//! over the user address and length, as natively the MMU makes the user range
//! one block. A buffer that runs over a page boundary spans frames that do not
//! follow each other in physical memory, each a pool of the page allocator:
//! KMiri makes the range one block, a user view (see `vmap.rs`), which ends
//! when the kernel returns to user mode.
//!
//! The view holds what the frames held, and what is written through it is in
//! the frames, seen through the kernel's mapping of physical memory while the
//! view lives and after it ended. A reference inside the range of a live view
//! is to that view. An address space finds only its own views: the same user
//! address in another one is other memory.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/user_view.rs"]
mod user_view;

use user_view::*;
use utils::at;

fn main() {
    unsafe {
        user_spaces();
        // What the program wrote: 0x400 bytes at the end of the first page,
        // 0x400 at the start of the second one.
        fill(A, 0xc00, 0x400, 0);
        fill(B, 0, 0x400, 0);

        // A reference across the page boundary.
        let buf: &[u8] = std::slice::from_raw_parts(at(U + 0xc00), 0x800);
        assert!(buf[..0x400].iter().enumerate().all(|(i, &b)| b == i as u8));
        assert!(buf[0x400..].iter().enumerate().all(|(i, &b)| b == i as u8));
        // A mutable one inside the range of the view, written through.
        let inner: &mut [u8] = std::slice::from_raw_parts_mut(at(U + 0xff0), 0x20);
        inner.fill(0xaa);
        // The frames show it, through their other mapping.
        assert_eq!(phys(A, 0xfff).read(), 0xaa);
        assert_eq!(phys(B, 0x0f).read(), 0xaa);
        // And so does the view, through an address with no provenance.
        assert_eq!(at(U + 0x1000).read(), 0xaa);

        // The same user address in the second address space is its frames.
        fill(C, 0xff0, 0x10, 0x50);
        fill(D, 0, 0x10, 0x60);
        switch_to(true);
        let other: &[u8] = std::slice::from_raw_parts(at(U + 0xff8), 0x10);
        assert_eq!(other[..8], [0x58, 0x59, 0x5a, 0x5b, 0x5c, 0x5d, 0x5e, 0x5f]);
        assert_eq!(other[8..], [0x60, 0x61, 0x62, 0x63, 0x64, 0x65, 0x66, 0x67]);
        return_to_user();
        switch_to(false);

        // The kernel returns to user mode in the first address space: its
        // view ends, and the frames keep what it held.
        return_to_user();
        assert_eq!(phys(B, 0x0f).read(), 0xaa);
        // A new reference makes a new view.
        let again: &[u8] = std::slice::from_raw_parts(at(U + 0xff0), 0x20);
        assert!(again.iter().all(|&b| b == 0xaa));
    }
}
