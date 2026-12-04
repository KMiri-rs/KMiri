//! Reading a slab heap object through a raw pointer after the object was
//! freed must be reported as UB, as Miri reports it for a Rust program.
//!
//! `Vec::as_ptr` hands out the buffer pointer without going through a
//! reference, and `Vec::with_capacity` does not go through a `Box` either, so
//! the pointer keeps whatever provenance the global allocator
//! gave it. The slot stays free when it is read.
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
    // SAFETY: none; this read is the use-after-free under test.
    let value = unsafe { stale.read() };
    ostd::miri_println!("heap-vec-raw-uaf: stale read was not reported ({value})");
}
