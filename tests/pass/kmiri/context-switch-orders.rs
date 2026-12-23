//@compile-flags: -Zkmiri-toml=dev/test_utils/no-paging.toml
//! What a context did before `kern_miri_context_switch` happens before what the context that
//! it switches to does next on that CPU: the two run on one CPU, one after the other. So a
//! kernel needs no lock for what its scheduler hands from one task to the next one, and this
//! is no data race. Nothing else orders the accesses here: both contexts exist before the
//! first one, and their ids are stored with `Relaxed`.

use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

unsafe extern "Rust" {
    fn kern_miri_context_create(
        func: fn(usize),
        arg: usize,
        stack_end: usize,
        stack_size: usize,
    ) -> usize;
    fn kern_miri_context_switch(context: usize);
}

static CONTEXTS: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
static mut SHARED_WORD: usize = 0;
const SHARED: *mut usize = &raw mut SHARED_WORD;

fn switch_to(n: usize) {
    unsafe { kern_miri_context_switch(CONTEXTS[n].load(Relaxed)) };
}

fn first(_: usize) {
    unsafe { SHARED.write(1) };
    switch_to(1);
    assert_eq!(unsafe { SHARED.read() }, 2);
}

fn second(_: usize) {
    unsafe {
        assert_eq!(SHARED.read(), 1);
        SHARED.write(2);
    }
    switch_to(0);
}

fn main() {
    for (n, task) in [first as fn(usize), second].into_iter().enumerate() {
        let stack_end = 0x7000000 + n * 0x200000;
        CONTEXTS[n].store(
            unsafe { kern_miri_context_create(task, 0, stack_end, 0x100000) },
            Relaxed,
        );
    }
    switch_to(0);
    assert_eq!(unsafe { SHARED.read() }, 2);
    // The second one ends as well.
    switch_to(1);
}
