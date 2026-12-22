//@compile-flags: -Zkmiri-toml=dev/test_utils/pool.toml -Zmiri-permissive-provenance
//! An allocator that moves an object frees the old block before
//! `kern_miri_object_realloc_end` tells so. Another CPU, or an interrupt
//! handler, may get that block first.

use std::sync::atomic::{AtomicUsize, Ordering};

/// For both size and alignment, when who frees is not told the layout.
const LAYOUT_UNKNOWN: usize = usize::MAX;

unsafe extern "Rust" {
    fn kern_miri_object_born(ptr: *mut u8, size: usize, align: usize) -> *mut u8;
    fn kern_miri_object_died(ptr: *mut u8, size: usize, align: usize) -> *mut u8;
    fn kern_miri_object_realloc_begin(ptr: *mut u8) -> *mut u8;
    fn kern_miri_object_realloc_end(
        old: *mut u8,
        new: *mut u8,
        size: usize,
        align: usize,
    ) -> *mut u8;
}

const POOL: usize = 0x2000000;

/// The block at `POOL + offset`, reached through its address as an allocator does.
fn block(offset: usize) -> *mut u8 {
    std::ptr::with_exposed_provenance_mut(POOL + offset)
}

/// The allocator moves the object to another block and hands out the old one.
unsafe fn moved() {
    unsafe {
        let old = kern_miri_object_born(block(0x100), 16, 8);
        old.cast::<u64>().write(7);
        let raw = kern_miri_object_realloc_begin(old);
        std::ptr::copy_nonoverlapping(raw, block(0x400), 16);
        let other = kern_miri_object_born(block(0x100), 32, 8).cast::<u64>();
        other.write(8);
        let new = kern_miri_object_realloc_end(old, block(0x400), 64, 8).cast::<u64>();
        assert_eq!((new.read(), other.read()), (7, 8));
        kern_miri_object_died(new.cast(), LAYOUT_UNKNOWN, LAYOUT_UNKNOWN);
        kern_miri_object_died(other.cast(), LAYOUT_UNKNOWN, LAYOUT_UNKNOWN);
    }
}

/// The allocator shrinks the object in place and hands out the tail.
unsafe fn shrunk() {
    unsafe {
        let old = kern_miri_object_born(block(0x100), 64, 8);
        old.cast::<u64>().write(7);
        let raw = kern_miri_object_realloc_begin(old);
        let tail = kern_miri_object_born(block(0x120), 32, 8).cast::<u64>();
        tail.write(8);
        let new = kern_miri_object_realloc_end(old, raw, 32, 8).cast::<u64>();
        assert_eq!((new.read(), tail.read()), (7, 8));
        kern_miri_object_died(new.cast(), LAYOUT_UNKNOWN, LAYOUT_UNKNOWN);
        kern_miri_object_died(tail.cast(), LAYOUT_UNKNOWN, LAYOUT_UNKNOWN);
    }
}

/// The new owner of the old block, on the same thread as an interrupt handler
/// is, reallocates it too.
unsafe fn nested() {
    unsafe {
        let old = kern_miri_object_born(block(0x100), 16, 8);
        old.cast::<u64>().write(7);
        let raw = kern_miri_object_realloc_begin(old);
        std::ptr::copy_nonoverlapping(raw, block(0x400), 16);
        let other = kern_miri_object_born(block(0x100), 16, 8);
        other.cast::<u64>().write(8);
        let raw = kern_miri_object_realloc_begin(other);
        std::ptr::copy_nonoverlapping(raw, block(0x500), 16);
        let other = kern_miri_object_realloc_end(other, block(0x500), 64, 8).cast::<u64>();
        let new = kern_miri_object_realloc_end(old, block(0x400), 64, 8).cast::<u64>();
        assert_eq!((new.read(), other.read()), (7, 8));
        kern_miri_object_died(new.cast(), LAYOUT_UNKNOWN, LAYOUT_UNKNOWN);
        kern_miri_object_died(other.cast(), LAYOUT_UNKNOWN, LAYOUT_UNKNOWN);
    }
}

/// The new owner of the old block, on another CPU, is still reallocating it
/// when the first reallocation ends.
unsafe fn interleaved() {
    static STEP: AtomicUsize = AtomicUsize::new(0);
    let wait = |step| {
        while STEP.load(Ordering::Acquire) != step {
            std::thread::yield_now();
        }
    };
    std::thread::scope(|s| unsafe {
        s.spawn(|| {
            wait(1);
            let other = kern_miri_object_born(block(0x100), 16, 8);
            other.cast::<u64>().write(8);
            let raw = kern_miri_object_realloc_begin(other);
            std::ptr::copy_nonoverlapping(raw, block(0x500), 16);
            STEP.store(2, Ordering::Release);
            wait(3);
            let other = kern_miri_object_realloc_end(other, block(0x500), 64, 8);
            assert_eq!(other.cast::<u64>().read(), 8);
            kern_miri_object_died(other, LAYOUT_UNKNOWN, LAYOUT_UNKNOWN);
        });
        let old = kern_miri_object_born(block(0x100), 16, 8);
        old.cast::<u64>().write(7);
        let raw = kern_miri_object_realloc_begin(old);
        std::ptr::copy_nonoverlapping(raw, block(0x400), 16);
        STEP.store(1, Ordering::Release);
        wait(2);
        let new = kern_miri_object_realloc_end(old, block(0x400), 64, 8);
        STEP.store(3, Ordering::Release);
        assert_eq!(new.cast::<u64>().read(), 7);
        kern_miri_object_died(new, LAYOUT_UNKNOWN, LAYOUT_UNKNOWN);
    });
}

fn main() {
    unsafe {
        moved();
        shrunk();
        nested();
        interleaved();
    }
}
