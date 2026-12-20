//@compile-flags: -Zkmiri-toml=dev/test_utils/smp2-paging.toml -Zmiri-permissive-provenance
//! CPU 0 makes a page a block (`kern_miri_pool_born`), and CPU 1 touches the
//! block without having synchronized with that. The access races with the
//! creation of the block, as with the creation of any allocation.

#[path = "../../../dev/test_utils/smp.rs"]
mod smp;
#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use std::hint::spin_loop;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use utils::*;

unsafe extern "Rust" {
    fn kern_miri_pool_born(ptr: *mut u8, size: usize, align: usize);
}

const PAGE: usize = 0x0300_0000;
const CPU1_STACK_END: usize = LINEAR + 0x0620_0000;

static BORN: AtomicBool = AtomicBool::new(false);

fn entry(_: usize) {
    while !BORN.load(Ordering::Relaxed) {
        spin_loop();
    }
    let slot = unsafe { AtomicUsize::from_ptr(ptr::with_exposed_provenance_mut(LINEAR + PAGE)) };
    slot.load(Ordering::Acquire); //~ ERROR: Data race detected
}

fn main() {
    unsafe { prepare_paging() };
    smp::start_with_stack(1, entry, 0, CPU1_STACK_END);
    unsafe {
        kern_miri_alloc_pages(PAGE, 1);
        zero_frames(PAGE, 1);
        kern_miri_pool_born(at(LINEAR + PAGE), 0x1000, 0x1000);
    }
    BORN.store(true, Ordering::Relaxed);
    loop {
        spin_loop();
    }
}
