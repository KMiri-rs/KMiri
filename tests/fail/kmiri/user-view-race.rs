//@revisions: freed returned before
//@compile-flags: -Zkmiri-toml=dev/test_utils/user-flow-smp2-tlb.toml -Zmiri-permissive-provenance

//! The kernel accesses two blocks of the page allocator through one reference over two
//! user pages (a user view, see `user-view`), and another CPU accesses one of them with no
//! order between the two. That the view ends does not lose the access that was made
//! through it, and that it is made does not lose the ones from before:
//! * `freed`: the other CPU frees the block, which ends the view;
//! * `returned`: it returns to user mode, which ends the view, and the program reads what
//!   the kernel wrote;
//! * `before`: it wrote to the block before the view was made.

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

unsafe extern "Rust" {
    fn kern_miri_pool_died(ptr: *mut u8, size: usize);
}

static READY: AtomicBool = AtomicBool::new(false);
static VIEWED: AtomicBool = AtomicBool::new(false);
/// The last word of user page 0, on frame `B`.
const LAST: usize = U + PAGE - 4;

fn wait(flag: &AtomicBool) {
    while !flag.load(Ordering::Relaxed) {
        spin_loop();
    }
}

fn block(frame: usize) -> *mut u8 {
    word(frame, 0).cast()
}

/// Its first step ends the view.
fn reads(_: *const u8) {
    UPtr::<u32>::new(LAST).load(); //~[returned] ERROR: Data race detected
    exit(0)
}

fn cpu1(_: usize) {
    if cfg!(before) {
        unsafe { word(B, PAGE / 4 - 1).write(1) };
        READY.store(true, Ordering::Relaxed);
        return;
    }
    wait(&VIEWED);
    if cfg!(freed) {
        unsafe { kern_miri_pool_died(block(B), PAGE) }; //~[freed] ERROR: Data race detected
    } else {
        run(1, reads);
    }
    READY.store(true, Ordering::Relaxed);
}

fn main() {
    prepare_user();
    map_user(0, B);
    map_user(1, A);
    for frame in [A, B] {
        unsafe { utils::kern_miri_pool_born(block(frame), PAGE, PAGE) };
    }
    start_cpu1(cpu1);
    if cfg!(before) {
        wait(&READY);
    }
    let buf: &mut [u8] = unsafe { std::slice::from_raw_parts_mut(utils::at(LAST), 8) }; //~[before] ERROR: Data race detected
    if cfg!(returned) {
        buf[0] = 1;
    } else {
        std::hint::black_box(buf[0]);
    }
    VIEWED.store(true, Ordering::Relaxed);
    if !cfg!(before) {
        wait(&READY);
    }
}
