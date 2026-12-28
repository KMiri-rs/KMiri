//@revisions: untyped pools
//@compile-flags: -Zkmiri-toml=dev/test_utils/user-flow-smp2-tlb.toml -Zmiri-permissive-provenance

//! While the kernel holds a reference over two user pages (a user view, see
//! `user-view`), the memory is an object. What atomic stores released comes
//! along when the view is made, and is in the pages when it ends, with what the
//! kernel released through the view. The pages are untyped, or (`pools`) blocks that
//! the page allocator handed out one by one.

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

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use tlb::{A, B, PAGE, U};
use user_flow::*;
use user_flow_paging::*;

/// The kernel stores it through the view.
const VIEWED: usize = 1;
static DONE: AtomicBool = AtomicBool::new(false);
const LAST: usize = U + PAGE - 4;

fn writer(_: *const u8) {
    write_data(0, 7);
    UPtr::<u32>::new(LAST).atomic_store(1);
    exit(0)
}

/// Resuming it ends the view.
fn reader(_: *const u8) {
    assert_eq!(UPtr::<u32>::new(LAST).atomic_load(), 1);
    assert_eq!(read_data(0), 7);
    exit(0)
}

fn cpu1(_: usize) {
    run(1, writer);
    tell();
    while load(word(B, VIEWED)) == 0 {
        std::hint::spin_loop();
    }
    assert_eq!(get(1), 8);
    DONE.store(true, Ordering::Relaxed);
}

fn main() {
    prepare_user();
    map_user(0, B);
    map_user(1, A);
    if cfg!(pools) {
        for frame in [A, B] {
            unsafe { utils::kern_miri_pool_born(word(frame, 0).cast(), PAGE, PAGE) };
        }
    }
    start_cpu1(cpu1);
    wait_told();
    // Nothing orders the store of `writer` before this, so the view is one of atomics: to
    // make a reference to plain bytes would be a read that races with it. The loads are
    // relaxed, so that only the load of `reader` can order `DATA[0]`.
    let words = unsafe { &*utils::at(LAST).cast::<[AtomicU32; 2]>() };
    assert_eq!(words.each_ref().map(|word| word.load(Ordering::Relaxed)), [1, 0]);
    set(1, 8);
    let viewed = unsafe { &*utils::at(U + 4 * VIEWED).cast::<AtomicU32>() };
    viewed.store(1, Ordering::Release);
    run(0, reader);
    while !DONE.load(Ordering::Relaxed) {
        std::hint::spin_loop();
    }
}
