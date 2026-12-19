//@compile-flags: -Zkmiri-toml=dev/test_utils/link-section-init-array.toml -Zmiri-permissive-provenance

//! A kernel has no runtime that runs the constructors of `.init_array`: it
//! walks the section itself (Asterinas does, for the `inventory` crate). When
//! the machine lays `.init_array` out as a `[[link_section]]`, the section is
//! the kernel's and the interpreter does not run the constructors before `main`.

// Kernels cast the symbol straight to its address.
#![allow(function_casts_as_integer)]

use std::sync::atomic::{AtomicUsize, Ordering};

static CALLS: AtomicUsize = AtomicUsize::new(0);

extern "C" fn first() {
    CALLS.fetch_add(1, Ordering::Relaxed);
}
extern "C" fn second() {
    CALLS.fetch_add(10, Ordering::Relaxed);
}

#[used]
#[unsafe(link_section = ".init_array")]
static FIRST: extern "C" fn() = first;
#[used]
#[unsafe(link_section = ".init_array")]
static SECOND: extern "C" fn() = second;

unsafe extern "C" {
    fn __sinit_array();
    fn __einit_array();
}

fn main() {
    // Nobody has run them.
    assert_eq!(CALLS.load(Ordering::Relaxed), 0);

    let size = size_of::<extern "C" fn()>();
    let start = __sinit_array as usize;
    let count = (__einit_array as usize - start) / size;
    assert_eq!(count, 2);
    for i in 0..count {
        let ctor = unsafe { *((start + i * size) as *const extern "C" fn()) };
        ctor();
    }
    assert_eq!(CALLS.load(Ordering::Relaxed), 11);
}
