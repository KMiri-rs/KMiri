//@compile-flags: -Zkmiri-toml=dev/test_utils/user-flow-smp2-pool.toml -Zmiri-permissive-provenance

//! A task whose user program, a Rust function (see user-flow-fork), runs on
//! another CPU still runs there itself: its kernel stack cannot be freed.

#[path = "../../../dev/test_utils/smp.rs"]
mod smp;
#[path = "../../../dev/test_utils/user_flow.rs"]
mod user_flow;
#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use std::ptr;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed};

use user_flow::*;
use user_step::{ACCESS, UserEntry, start, user_step};

unsafe extern "Rust" {
    fn kern_miri_object_born(ptr: *mut u8, size: usize, align: usize) -> *mut u8;
    fn kern_miri_object_died(ptr: *mut u8, size: usize, align: usize) -> *mut u8;
    fn kern_miri_context_create(
        func: fn(usize),
        arg: usize,
        stack_end: usize,
        stack_size: usize,
    ) -> usize;
    fn kern_miri_context_switch(thread: usize);
}

const POOL: usize = 0x2000000;

static TASK: AtomicUsize = AtomicUsize::new(0);
/// The program runs.
static RUNS: AtomicU32 = AtomicU32::new(0);

fn program(data: *const u8) {
    UPtr::<u32>::new(start_words(data)[0]).atomic_store(1);
    loop {}
}

fn task(_: usize) {
    let mut pos = start(address_of(program), (&raw const RUNS).expose_provenance());
    let mut why = UserEntry::default();
    while user_step(1, &mut pos, &mut why) == ACCESS {
        why.words[3] = 1;
    }
}

fn other_cpu(_: usize) {
    unsafe { kern_miri_context_switch(TASK.load(Relaxed)) };
}

fn main() {
    unsafe {
        let stack = kern_miri_object_born(ptr::with_exposed_provenance_mut(POOL), 0x10000, 16);
        let end = stack.expose_provenance() + 0x10000;
        TASK.store(kern_miri_context_create(task, 0, end, 0x10000), Relaxed);
        smp::start(1, other_cpu, 0);
        while RUNS.load(Relaxed) == 0 {}
        kern_miri_object_died(ptr::with_exposed_provenance_mut(POOL), usize::MAX, usize::MAX); //~ ERROR: holds the stack of a thread running on a CPU
    }
}
