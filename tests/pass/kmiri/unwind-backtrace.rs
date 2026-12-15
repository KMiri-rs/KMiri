//@compile-flags: -Zkmiri-toml=dev/test_utils/no-paging.toml

//! `_Unwind_Backtrace` of the `unwinding` crate (OSTD's `print_stack_trace` calls it)
//! captures the machine registers with inline asm and walks the stack with the
//! `.eh_frame` unwind tables, neither of which a kernel under KMiri has. KMiri answers
//! the call instead: it prints the interpreter's stack to stderr and returns
//! `END_OF_STACK` without calling `trace`, as a native walk that found no frame would.

use std::ffi::c_void;

type Trace = extern "C" fn(ctx: *mut c_void, arg: *mut c_void) -> i32;

/// The kernel's definition, as in the `unwinding` crate: inline asm that KMiri cannot run.
#[unsafe(no_mangle)]
pub extern "C" fn _Unwind_Backtrace(_trace: Trace, _arg: *mut c_void) -> i32 {
    unsafe { core::arch::asm!("ud2", options(noreturn)) }
}

extern "C" fn count_frame(_ctx: *mut c_void, arg: *mut c_void) -> i32 {
    unsafe { *arg.cast::<usize>() += 1 };
    0
}

#[inline(never)]
fn print_stack_trace() -> (i32, usize) {
    let mut frames = 0usize;
    let reason = _Unwind_Backtrace(count_frame, (&raw mut frames).cast());
    (reason, frames)
}

fn main() {
    const END_OF_STACK: i32 = 5;
    assert_eq!(print_stack_trace(), (END_OF_STACK, 0));
}
