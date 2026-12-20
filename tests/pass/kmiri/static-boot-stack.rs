//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! A kernel's boot stack is often a `static` (`static mut BOOT_STACK: [u8; N]`)
//! that its entry code switches to before anything names the static. A thread
//! that runs on it has its locals inside the static. When the kernel first
//! accesses the static itself (to put a marker at the bottom of the stack),
//! the locals on it keep their values.

use std::hint::black_box;
use std::sync::atomic::{AtomicBool, Ordering};

unsafe extern "Rust" {
    fn kern_miri_context_create(
        func: fn(usize),
        arg: usize,
        stack_end: usize,
        stack_size: usize,
    ) -> usize;
    fn kern_miri_context_switch(thread: usize);
}

const STACK_SIZE: usize = 0x4000;

#[repr(align(4096))]
struct Stack([u8; STACK_SIZE]);

static mut BOOT_STACK: Stack = Stack([0; STACK_SIZE]);
static DONE: AtomicBool = AtomicBool::new(false);

fn on_boot_stack(bottom: usize) {
    let local = black_box([0x5au8; 64]);
    let addr = (&raw const local).addr();
    assert!((bottom..bottom + STACK_SIZE).contains(&addr), "the local is on the boot stack");
    // The first access to the static: a marker at the bottom of the stack.
    unsafe { (&raw mut BOOT_STACK.0[0]).write(0xa5) };
    assert_eq!(local, [0x5a; 64]);
    assert_eq!(unsafe { (&raw const BOOT_STACK.0[0]).read() }, 0xa5);
    DONE.store(true, Ordering::SeqCst);
}

fn main() {
    let bottom = (&raw const BOOT_STACK).addr();
    unsafe {
        let thread = kern_miri_context_create(on_boot_stack, bottom, bottom + STACK_SIZE, STACK_SIZE);
        kern_miri_context_switch(thread);
    }
    assert!(DONE.load(Ordering::SeqCst));
}
