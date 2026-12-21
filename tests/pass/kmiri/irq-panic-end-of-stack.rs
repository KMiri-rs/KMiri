//@compile-flags: -Zkmiri-toml=dev/test_utils/no-paging.toml
//! The interrupt entry is the outermost frame of a panic in a handler, as
//! behind the assembly stub that calls it on a processor:
//! `_Unwind_RaiseException` of the `unwinding` crate finds a `catch_unwind`
//! inside the handler, but none in the interrupted code, a handler that this
//! interrupt nests in included. There it returns `END_OF_STACK`, unwinds
//! nothing, and the kernel goes on from there.

#![feature(core_intrinsics)]
#![allow(internal_features)]

use std::ffi::c_void;
use std::ptr;

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

const END_OF_STACK: i32 = 5;

/// The kernel's definition, as in the `unwinding` crate: KMiri answers it.
#[unsafe(no_mangle)]
pub extern "C-unwind" fn _Unwind_RaiseException(_exception: *mut c_void) -> i32 {
    unsafe { core::arch::asm!("ud2", options(noreturn)) }
}

/// Raises an exception as the end of a panic of the kernel does. Returns if
/// nothing catches it.
fn raise_exception() -> i32 {
    let mut exception = 0u128;
    _Unwind_RaiseException((&raw mut exception).cast())
}

/// Whether an exception came out of `f`, as `catch_unwind` of the `unwinding`
/// crate finds out.
fn catches(f: fn()) -> bool {
    fn call(f: *mut u8) {
        unsafe { (*f.cast::<fn()>())() }
    }
    fn caught(_f: *mut u8, exception: *mut u8) {
        assert_ne!(exception, ptr::null_mut());
    }
    let mut f = f;
    unsafe { core::intrinsics::catch_unwind(call, (&raw mut f).cast(), caught) }
}

fn panic_is_caught() -> bool {
    catches(|| {
        raise_exception();
    })
}

/// How deep in handlers `entry` runs.
static mut DEPTH: usize = 0;
/// What an exception that nothing in the handler catches returns, for the
/// inner handler and then for the outer one.
static mut REASONS: Vec<i32> = Vec::new();

fn entry(_kind: u32, _line: u32) {
    unsafe { DEPTH += 1 };
    if unsafe { DEPTH } == 1 {
        irq::enable();
        assert!(!catches(irq::raise));
        irq::disable();
    }
    assert!(panic_is_caught());
    unsafe { (*&raw mut REASONS).push(raise_exception()) };
}

fn main() {
    irq::register_entry(entry);
    irq::enable();
    assert!(!catches(irq::raise));
    assert_eq!(unsafe { &*&raw const REASONS }, &[END_OF_STACK, END_OF_STACK]);

    // The interrupted code still finds its own.
    assert!(panic_is_caught());
}
