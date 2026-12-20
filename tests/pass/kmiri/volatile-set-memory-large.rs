//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! `volatile_set_memory` of more than the top of memory that the memory map
//! reserves for the objects KMiri makes itself (64 KiB by default), on untyped
//! pages, as a kernel clears 32 frames at once.
//!
//! Expected: every byte is set. KMiri used to take a buffer of the whole length
//! from that reserved memory and stopped with "no room for an object".

#![feature(core_intrinsics)]
#![allow(internal_features)]

use core::intrinsics::volatile_set_memory;

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

const LEN: usize = 32 * 0x1000;

fn main() {
    unsafe {
        prepare_paging();
        kern_miri_alloc_pages(SRC, 32);
        volatile_set_memory(at(LINEAR + SRC), 0xcd, LEN);
        let mut page = [0u8; 0x1000];
        for offset in (0..LEN).step_by(page.len()) {
            kern_miri_copy(page.as_mut_ptr(), at(LINEAR + SRC + offset), page.len(), std::ptr::null_mut());
            assert!(page.iter().all(|&b| b == 0xcd));
        }
    }
}
