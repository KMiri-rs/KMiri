//! What a kernel prints with `kern_miri_console_write` goes to standard output
//! as it is.

unsafe extern "Rust" {
    fn kern_miri_console_write(ptr: *const u8, len: usize);
}

fn print(bytes: &[u8]) {
    unsafe { kern_miri_console_write(bytes.as_ptr(), bytes.len()) }
}

fn main() {
    print(b"hello ");
    print(b"");
    print("from the kernel: \u{4f60}\u{597d}\n".as_bytes());
}
