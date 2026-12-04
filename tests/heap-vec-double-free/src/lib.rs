//! Freeing a slab heap object twice must be reported as UB, as Miri reports
//! it for a Rust program.
//!
//! The two `Vec`s share one buffer, whose pointer never went through a
//! reference. Dropping the second frees the buffer again.
//!
//! Expected: Undefined Behavior at the second drop.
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
    // SAFETY: none; the copy shares the buffer, which is the bug under test.
    let copy = unsafe { core::ptr::read(&words) };
    drop(words);
    ostd::miri_println!("heap-vec-double-free: freeing the buffer again");
    drop(copy);
    ostd::miri_println!("heap-vec-double-free: double free was not reported");
}
