//@compile-flags: -Zkmiri-toml=dev/test_utils/tlb.toml -Zmiri-permissive-provenance
//! A thread ends when the page frames that hold its stack are freed, and its
//! locals with it: reading one of them afterwards is a use after free. The
//! kernel gave the stack as a mapped range of its own; it unmaps the range
//! before it frees the frames.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/tlb_util.rs"]
mod tlb;

use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};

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
static LOCAL: AtomicPtr<u64> = AtomicPtr::new(std::ptr::null_mut());

fn victim(_: usize) {
    let mut local = 5u64;
    LOCAL.store(&raw mut local, Ordering::SeqCst);
    unsafe { kern_miri_context_switch(OTHER.load(Ordering::SeqCst)) };
}

fn other(_: usize) {
    unsafe {
        map(0, 0);
        map(1, 0);
        kern_miri_tlb_flush_all(true);
        kern_miri_dealloc_pages(A, 1);
        kern_miri_dealloc_pages(B, 1);
        let _value = LOCAL.load(Ordering::SeqCst).read(); //~ ERROR: has been freed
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
