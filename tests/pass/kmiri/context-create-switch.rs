//@compile-flags: -Zkmiri-toml=dev/test_utils/no-paging.toml
//! `kern_miri_context_create` makes a context that starts at `func(arg)` on
//! its own stack the first time `kern_miri_context_switch` switches to it;
//! until then it does not run.

use std::hint::spin_loop;
use std::sync::atomic::{AtomicUsize, Ordering};

static RAN: AtomicUsize = AtomicUsize::new(0);

unsafe extern "Rust" {
    fn kern_miri_context_create(
        func: fn(usize),
        arg: usize,
        stack_end: usize,
        stack_size: usize,
    ) -> usize;
    fn kern_miri_context_switch(context: usize);
}

fn task(arg: usize) {
    RAN.store(arg, Ordering::SeqCst);
}

fn main() {
    let context = unsafe { kern_miri_context_create(task, 7, 0x7000000, 0x100000) };
    for _ in 0..200 {
        spin_loop();
    }
    assert_eq!(RAN.load(Ordering::SeqCst), 0);
    unsafe { kern_miri_context_switch(context) };
    assert_eq!(RAN.load(Ordering::SeqCst), 7);
}
