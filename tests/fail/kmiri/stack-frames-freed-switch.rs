//@compile-flags: -Zkmiri-toml=dev/test_utils/tlb.toml -Zmiri-permissive-provenance
//! A thread ends when the page frames that hold its stack are freed: switching
//! to it afterwards is reported. The kernel unmaps the stack first and does
//! not flush the TLB (the range is not used again), then returns the frames
//! one at a time; neither is an error.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/tlb_util.rs"]
mod tlb;

use std::sync::atomic::{AtomicUsize, Ordering};

use tlb::*;
use utils::*;

unsafe extern "Rust" {
    fn kern_miri_context_create(
        func: fn(usize),
        arg: usize,
        stack_end: usize,
        stack_size: usize,
    ) -> usize;
    fn kern_miri_context_switch(thread: usize);
}

/// The frames of the stack of `other`, in the window at `LINEAR`.
const OTHER_STACK: usize = 0x0402_0000;

static VICTIM: AtomicUsize = AtomicUsize::new(0);
static OTHER: AtomicUsize = AtomicUsize::new(0);

fn victim(_: usize) {
    let local = [7u8; 64];
    unsafe { kern_miri_context_switch(OTHER.load(Ordering::SeqCst)) };
    std::hint::black_box(local);
}

fn other(_: usize) {
    unsafe {
        map(0, 0);
        map(1, 0);
        kern_miri_dealloc_pages(A, 1);
        kern_miri_dealloc_pages(B, 1);
        kern_miri_context_switch(VICTIM.load(Ordering::SeqCst)); //~ ERROR: stack was freed
    }
}

fn main() {
    unsafe {
        prepare();
        map(0, A | PRESENT | WRITABLE);
        map(1, B | PRESENT | WRITABLE);
        kern_miri_alloc_pages(OTHER_STACK, 4);
        VICTIM.store(
            kern_miri_context_create(victim, 0, U + 2 * PAGE, 2 * PAGE),
            Ordering::SeqCst,
        );
        OTHER.store(
            kern_miri_context_create(other, 0, LINEAR + OTHER_STACK + 4 * PAGE, 4 * PAGE),
            Ordering::SeqCst,
        );
        kern_miri_context_switch(VICTIM.load(Ordering::SeqCst));
    }
}
