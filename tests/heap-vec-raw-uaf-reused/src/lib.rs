//! Reading a freed slab heap object through a raw pointer must be reported as
//! UB even after the slot was handed out again to a new object of the same
//! size, as Miri reports it for a Rust program.
//!
//! `Vec::as_ptr` hands out the buffer pointer without going through a
//! reference. The slab allocator hands the most recently freed slot out
//! first, so the new vector lives at the old address.
//!
//! Expected: Undefined Behavior (use-after-free) at the read below.
#![no_std]
#![feature(format_args_nl)]

extern crate alloc;

use alloc::vec::Vec;

/// A vector built without a `Box` (unlike `vec!`), so that its buffer
/// pointer comes straight from the global allocator.
fn make_words(first: u64) -> Vec<u64> {
    let mut words = Vec::with_capacity(3);
    words.extend_from_slice(&[first, first + 1, first + 2]);
    words
}

#[ostd::ktest::miri_main]
fn kernel_main() {
    let words = make_words(1);
    let stale = words.as_ptr();
    drop(words);
    let fresh = make_words(7);
    assert_eq!(fresh.as_ptr(), stale, "the slot was not reused");
    // SAFETY: none; this read is the use-after-free under test.
    let value = unsafe { stale.read() };
    ostd::miri_println!("heap-vec-raw-uaf-reused: stale read was not reported ({value})");
    drop(fresh);
}
