//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! `volatile_copy_memory` is a kernel's `memcpy` between memory of any kind
//! (OSTD's `mm::io`): between Rust objects, untyped pages reached through
//! plain addresses, or one of each. It is the copy of `kern_miri_copy`
//! (`kernel-copy-*.rs`), so the kernel can keep the intrinsic it uses
//! natively.
//!
//!   pattern (Rust array) --> SRC page (untyped) --> DST page (untyped)
//!                        --> back (Rust array)
//!
//! The count is in units of the pointee type, and the ranges may overlap.

#![feature(core_intrinsics)]
#![allow(internal_features)]

use core::intrinsics::volatile_copy_memory;

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        prepare_paging();
        kern_miri_alloc_pages(SRC, 1);
        kern_miri_alloc_pages(DST, 1);

        // A Rust object into untyped pages.
        let pattern: [u8; 17] = core::array::from_fn(|i| i as u8 + 1);
        volatile_copy_memory(at(LINEAR + SRC + 5), pattern.as_ptr(), pattern.len());
        // Untyped pages to untyped pages.
        volatile_copy_memory(at(LINEAR + DST + 100), at(LINEAR + SRC + 5), pattern.len());
        // Untyped pages into a Rust object.
        let mut back = [0u8; 17];
        volatile_copy_memory(back.as_mut_ptr(), at(LINEAR + DST + 100), back.len());
        assert_eq!(back, pattern);

        // Between Rust objects, in units of `u32`.
        let words = [0x1111_1111u32, 0x2222_2222, 0x3333_3333];
        let mut copy = [0u32; 3];
        volatile_copy_memory(copy.as_mut_ptr(), words.as_ptr(), 3);
        assert_eq!(copy, words);

        // Overlapping ranges on untyped pages: as `memmove`.
        volatile_copy_memory(at(LINEAR + SRC + 9), at(LINEAR + SRC + 5), pattern.len());
        volatile_copy_memory(back.as_mut_ptr(), at(LINEAR + SRC + 9), back.len());
        assert_eq!(back, pattern);
    }
}
