//@compile-flags: -Zkmiri-toml=dev/test_utils/user-flow-smp2-tlb.toml -Zmiri-permissive-provenance

//! The page allocator hands out a frame that a reference of the kernel over two user pages
//! (a user view, see `user-view`) still holds, and the kernel returns to user mode, where
//! views end. That does not lose when the block came to be: another CPU that accesses the
//! block with no order after that races with it.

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
use std::sync::atomic::{AtomicBool, Ordering};

use tlb::{A, B, PAGE, U};
use user_flow::*;
use user_flow_paging::*;

static DONE: AtomicBool = AtomicBool::new(false);

fn exits(_: *const u8) {
    exit(0)
}

fn cpu1(_: usize) {
    wait_told();
    unsafe { word(B, 0).write(1) }; //~ ERROR: Data race detected
    DONE.store(true, Ordering::Relaxed);
}

fn main() {
    prepare_user();
    map_user(0, B);
    map_user(1, A);
    start_cpu1(cpu1);
    let buf: &[u8] = unsafe { std::slice::from_raw_parts(utils::at(U + PAGE - 4), 8) };
    assert_eq!(buf, [0; 8]);
    unsafe { utils::kern_miri_pool_born(word(B, 0).cast(), PAGE, PAGE) };
    run(0, exits);
    // Orders nothing.
    tell();
    while !DONE.load(Ordering::Relaxed) {
        spin_loop();
    }
}
