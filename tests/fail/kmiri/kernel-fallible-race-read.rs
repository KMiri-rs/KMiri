//@compile-flags: -Zkmiri-toml=dev/test_utils/kernel-fallible-race.toml -Zmiri-permissive-provenance -Zmiri-deterministic-concurrency

//! A copy of the kernel that may fault writes a buffer, and the kernel reads
//! the buffer on another CPU with a plain read, synchronized with nothing.

use std::thread;

unsafe extern "Rust" {
    fn kern_miri_copy(dst: *mut u8, src: *const u8, len: usize, fault: *mut [usize; 2]) -> usize;
}

static mut BUF: [u8; 8] = [0; 8];

fn main() {
    let buf = (&raw mut BUF).expose_provenance();
    let cpu = thread::spawn(move || unsafe { (buf as *const u8).read() }); //~ ERROR: Data race detected between (1) write that may fault on thread `main` and (2) non-atomic read on thread `unnamed-1`
    let mut fault = [0usize; 2];
    assert_eq!(unsafe { kern_miri_copy(buf as *mut u8, [1; 8].as_ptr(), 8, &mut fault) }, 8);
    cpu.join().unwrap();
}
