//@compile-flags: -Zkmiri-toml=dev/test_utils/pool.toml -Zmiri-permissive-provenance
//! A thread ends with its stack inside its allocator, between
//! `kern_miri_object_realloc_begin` and `kern_miri_object_realloc_end`: the
//! object ends with it, and the allocator may hand the block out again.

/// For both size and alignment, when who frees is not told the layout.
const LAYOUT_UNKNOWN: usize = usize::MAX;

unsafe extern "Rust" {
    fn kern_miri_object_born(ptr: *mut u8, size: usize, align: usize) -> *mut u8;
    fn kern_miri_object_died(ptr: *mut u8, size: usize, align: usize) -> *mut u8;
    fn kern_miri_object_realloc_begin(ptr: *mut u8) -> *mut u8;
    fn kern_miri_context_create(
        func: fn(usize),
        arg: usize,
        stack_end: usize,
        stack_size: usize,
    ) -> usize;
    fn kern_miri_context_switch(thread: usize);
}

use std::sync::atomic::{AtomicUsize, Ordering};

const POOL: usize = 0x2000000;
const STACK: usize = 0x10000;
static REAPER: AtomicUsize = AtomicUsize::new(0);
static STACK_PTR: AtomicUsize = AtomicUsize::new(0);

/// The block at `POOL + offset`, reached through its address as an allocator does.
fn block(offset: usize) -> *mut u8 {
    std::ptr::with_exposed_provenance_mut(POOL + offset)
}

fn dying(_: usize) {
    unsafe {
        let object = kern_miri_object_born(block(STACK), 16, 8);
        kern_miri_object_realloc_begin(object);
        kern_miri_context_switch(REAPER.load(Ordering::SeqCst));
    }
    unreachable!();
}

fn reaper(_: usize) {
    unsafe {
        kern_miri_object_died(
            std::ptr::with_exposed_provenance_mut(STACK_PTR.load(Ordering::SeqCst)),
            LAYOUT_UNKNOWN,
            LAYOUT_UNKNOWN,
        );
        for value in 0..3 {
            let object = kern_miri_object_born(block(STACK), 32, 8);
            object.cast::<u64>().write(value);
            assert_eq!(object.cast::<u64>().read(), value);
            kern_miri_object_died(object, LAYOUT_UNKNOWN, LAYOUT_UNKNOWN);
        }
    }
    println!("reaped");
    std::process::exit(0);
}

fn main() {
    unsafe {
        let stack = kern_miri_object_born(block(0), STACK, 16);
        STACK_PTR.store(stack.expose_provenance(), Ordering::SeqCst);
        let dying = kern_miri_context_create(dying, 0, stack.addr() + STACK, STACK);
        REAPER.store(kern_miri_context_create(reaper, 0, 0x6000000, 0x100000), Ordering::SeqCst);
        kern_miri_context_switch(dying);
    }
}
