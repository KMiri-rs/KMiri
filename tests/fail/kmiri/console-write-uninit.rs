//! `kern_miri_console_write` reads what it prints as the code that calls it
//! would.

use std::mem::MaybeUninit;

unsafe extern "Rust" {
    fn kern_miri_console_write(ptr: *const u8, len: usize);
}

fn main() {
    let mut text = [MaybeUninit::<u8>::uninit(); 4];
    text[0].write(b'a');
    unsafe { kern_miri_console_write(text.as_ptr().cast(), 1) };
    unsafe { kern_miri_console_write(text.as_ptr().cast(), 4) }; //~ ERROR: uninitialized
}
