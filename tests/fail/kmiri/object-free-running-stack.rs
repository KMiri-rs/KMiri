//@compile-flags: -Zkmiri-toml=dev/test_utils/pool.toml -Zmiri-permissive-provenance
//! Freeing the object that holds the stack of the running thread is reported.

/// For both size and alignment, when who frees is not told the layout.
const LAYOUT_UNKNOWN: usize = usize::MAX;

unsafe extern "Rust" {
    fn kern_miri_object_born(ptr: *mut u8, size: usize, align: usize) -> *mut u8;
    fn kern_miri_object_died(ptr: *mut u8, size: usize, align: usize) -> *mut u8;
}

const POOL: usize = 0x2000000;

/// The block at `POOL + offset`, reached through its address as an allocator does.
fn block(offset: usize) -> *mut u8 {
    std::ptr::with_exposed_provenance_mut(POOL + offset)
}

unsafe extern "Rust" {
    fn kern_miri_context_create(
        func: fn(usize),
        arg: usize,
        stack_end: usize,
        stack_size: usize,
    ) -> usize;
    fn kern_miri_context_switch(thread: usize);
}

fn entry(stack: usize) {
    unsafe { kern_miri_object_died(std::ptr::with_exposed_provenance_mut(stack), LAYOUT_UNKNOWN, LAYOUT_UNKNOWN) }; //~ ERROR: holds the stack of a thread running on a CPU
}

fn main() {
    unsafe {
        let stack = kern_miri_object_born(block(0), 0x10000, 16);
        let thread = kern_miri_context_create(
            entry,
            stack.expose_provenance(),
            stack.addr() + 0x10000,
            0x10000,
        );
        kern_miri_context_switch(thread);
    }
}
