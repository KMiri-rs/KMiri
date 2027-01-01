//@compile-flags: -Zkmiri-toml=dev/test_utils/user-flow-smp2-tlb.toml -Zmiri-permissive-provenance

//! The kernel makes a reference over two user pages (a user view, see `user-view`), and
//! returns to user mode, which ends the view, while a thread of the program on another
//! CPU polls a word there. Neither is an access that the thread races with.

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

fn polls(_: *const u8) {
    while UPtr::<u32>::new(U).atomic_load() == 0 {}
    exit(0)
}

fn returns(_: *const u8) {
    for _ in 0..50 {
        UPtr::<u32>::new(U + 4).load();
    }
    UPtr::<u32>::new(U).atomic_store(1);
    exit(0)
}

fn cpu1(_: usize) {
    tell();
    run(1, polls);
}

fn for_a_while() {
    for _ in 0..500 {
        spin_loop();
    }
}

fn main() {
    prepare_user();
    map_user(0, B);
    map_user(1, A);
    start_cpu1(cpu1);
    wait_told();
    for_a_while();
    let buf: &[u8] = unsafe { std::slice::from_raw_parts(utils::at(U + PAGE - 4), 8) };
    assert_eq!(buf, [0; 8]);
    for_a_while();
    run(0, returns);
}
