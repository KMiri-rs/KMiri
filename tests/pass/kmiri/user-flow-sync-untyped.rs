//@compile-flags: -Zkmiri-toml=dev/test_utils/user-flow-smp2-tlb.toml -Zmiri-permissive-provenance

//! As `user-flow-sync-kernel`, with the atomic words on pages of user memory,
//! which are no objects of the kernel: what a store there released is with the
//! bytes, whichever address, and whichever TLB entry, led to them.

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

use std::hint::spin_loop;

use tlb::{A, B, PAGE, U};
use user_flow::*;
use user_flow_paging::*;

fn user_word(page: usize, i: usize) -> UPtr<u32> {
    UPtr::new(U + page * PAGE).at(i)
}

/// On CPU 0, where the entry of page 0 for frame `A` is in the TLB.
fn program(_: *const u8) {
    // The kernel stores, the program loads.
    while user_word(0, 0).atomic_load() == 0 {}
    assert_eq!(read_data(0), 7);
    // The program stores, the kernel loads.
    write_data(1, 8);
    user_word(0, 1).atomic_store(1);
    // The program goes on with the release sequence of the kernel.
    while user_word(0, 2).compare_exchange(1, 2) != 1 {}
    assert_eq!(read_data(2), 9);
    exit(0)
}

/// On CPU 1.
fn writer(_: *const u8) {
    write_data(3, 10);
    // Page 1 is frame `A` as well. The word next to it is no part of it.
    user_word(1, 3).atomic_store(1);
    user_word(1, 4).store(1);
    // 8 bytes, of which the reader loads one half.
    write_data(4, 11);
    UPtr::<u64>::new(U + PAGE + 32).atomic_store(1 << 32 | 1);
    exit(0)
}

/// On CPU 0. The page table maps page 0 to frame `B` by now, but the program
/// loads the word of `writer`: the old entry is still in the TLB.
fn stale_reader(_: *const u8) {
    while user_word(0, 3).atomic_load() == 0 {}
    assert_eq!(read_data(3), 10);
    while user_word(0, 9).atomic_load() == 0 {}
    assert_eq!(read_data(4), 11);
    exit(0)
}

fn cpu1(_: usize) {
    set(0, 7);
    replace(word(A, 0), 0, 1);
    while load(word(A, 1)) == 0 {
        spin_loop();
    }
    assert_eq!(get(1), 8);
    set(2, 9);
    replace(word(A, 2), 0, 1);
    while load(word(A, 2)) != 2 {
        spin_loop();
    }
    run(1, writer);
}

fn main() {
    prepare_user();
    map_user(0, A);
    map_user(1, A);
    start_cpu1(cpu1);
    run(0, program);
    map_user(0, B);
    run(2, stale_reader);
}
