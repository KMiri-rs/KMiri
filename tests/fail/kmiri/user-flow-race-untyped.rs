//@revisions: copied stored half reused stale viewed freed
//@compile-flags: -Zkmiri-toml=dev/test_utils/user-flow-smp2-tlb.toml -Zmiri-permissive-provenance
//@error-in-other-file: Data race detected

//! A program stores an atomic word on a page of user memory, and a program on
//! another CPU loads one at the same address, but not what the first one
//! stored. The two are not synchronized, and the data that the kernel writes for
//! one and reads for the other is raced for:
//! - `copied`: a copy of the kernel replaced the word;
//! - `stored`: a plain store of the reader did;
//! - `half`: a plain store replaced this half of the 8 bytes that were stored;
//! - `reused`: the page was freed, and handed out again;
//! - `stale`: the load goes through a stale TLB entry, to another page;
//! - `viewed`: the kernel replaced the word through a reference over two pages;
//! - `freed`: the page was freed, and handed out again, while there was such a reference.

#[path = "../../../dev/test_utils/smp.rs"]
mod smp;
#[path = "../../../dev/test_utils/tlb_util.rs"]
mod tlb;
#[path = "../../../dev/test_utils/user_flow.rs"]
mod user_flow;
#[path = "../../../dev/test_utils/user_flow_paging.rs"]
mod user_flow_paging;
#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;
#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use tlb::{A, B, PAGE, U};
use user_flow::*;
use user_flow_paging::*;

/// The word of the writer is on frame `B`.
fn writer(_: *const u8) {
    write_data(0, 7);
    if cfg!(half) {
        UPtr::<u64>::new(U + PAGE).atomic_store(1);
    } else {
        UPtr::<u32>::new(U + PAGE).atomic_store(1);
    }
    exit(0)
}

fn reader(_: *const u8) {
    let word = UPtr::<u32>::new(U).at(if cfg!(half) { 1 } else { 0 });
    if cfg!(any(stored, half)) {
        word.store(2);
    }
    let expected = if cfg!(any(copied, stored, half, viewed)) { 2 } else { 0 };
    assert_eq!(word.atomic_load(), expected);
    read_data(0);
    exit(0)
}

fn cpu1(_: usize) {
    run(1, writer);
    tell();
}

fn main() {
    prepare_user();
    map_user(1, B);
    if cfg!(stale) {
        map_user(0, A);
        tlb::read(0);
    }
    map_user(0, B);
    start_cpu1(cpu1);
    wait_told();
    unsafe {
        if cfg!(copied) {
            let two = 2u32;
            utils::write_frames(B, (&raw const two).cast(), 4);
        } else if cfg!(reused) {
            tlb::kern_miri_dealloc_pages(B, 1);
            utils::kern_miri_alloc_pages(B, 1);
            utils::zero_frames(B, 1);
        } else if cfg!(any(viewed, freed)) {
            // Pages 0 and 1 are both frame `B`, which a view cannot have twice.
            map_user(1, A);
            tlb::kern_miri_tlb_flush_all(true);
            let view: &mut [u8] = std::slice::from_raw_parts_mut(utils::at(U), PAGE + 1);
            if cfg!(viewed) {
                view[..4].copy_from_slice(&2u32.to_ne_bytes());
            } else {
                tlb::kern_miri_dealloc_pages(B, 1);
                utils::kern_miri_alloc_pages(B, 1);
                utils::zero_frames(B, 1);
            }
        }
    }
    run(0, reader);
}
