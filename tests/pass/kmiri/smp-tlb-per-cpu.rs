//@compile-flags: -Zkmiri-toml=dev/test_utils/smp2-tlb.toml -Zmiri-permissive-provenance
//! Every CPU has a TLB of its own. Both CPUs cache the translation of a page;
//! CPU 0 changes the mapping and flushes its own entry. CPU 1 still reaches
//! the old frame (a warning), until it flushes its entry too.

#[path = "../../../dev/test_utils/smp.rs"]
mod smp;
#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/tlb_util.rs"]
mod tlb;

use std::hint::spin_loop;
use std::sync::atomic::{AtomicUsize, Ordering};

use tlb::*;

/// CPU 1 runs on a stack in the window at `LINEAR`.
const CPU1_STACK_END: usize = utils::LINEAR + 0x0620_0000;

/// The steps of the two CPUs, in turn.
static STEP: AtomicUsize = AtomicUsize::new(0);

fn wait_for(step: usize) {
    while STEP.load(Ordering::Acquire) != step {
        spin_loop();
    }
}

fn entry(_: usize) {
    assert_eq!(read(0), 0xa0);
    STEP.store(1, Ordering::Release);
    wait_for(2);
    // CPU 0 flushed its own entry only.
    assert_eq!(read(0), 0xa0);
    unsafe { kern_miri_tlb_flush_addr(U) };
    assert_eq!(read(0), 0xb0);
    STEP.store(3, Ordering::Release);
}

fn main() {
    unsafe {
        prepare();
        map(0, A | PRESENT | WRITABLE);
    }
    assert_eq!(read(0), 0xa0);
    smp::start_with_stack(1, entry, 0, CPU1_STACK_END);
    wait_for(1);
    unsafe {
        map(0, B | PRESENT | WRITABLE);
        kern_miri_tlb_flush_addr(U);
    }
    assert_eq!(read(0), 0xb0);
    STEP.store(2, Ordering::Release);
    wait_for(3);
}
