//@revisions: inline file syz
//@compile-flags: -Zmiri-permissive-provenance
//@[inline]compile-flags: -Zkmiri-toml=dev/test_utils/user-script.toml
//@[file]compile-flags: -Zkmiri-toml=dev/test_utils/user-script-file.toml
//@[syz]compile-flags: -Zkmiri-toml=dev/test_utils/user-script-syz.toml
//@[syz]rustc-env: KMIRI_SYZ2KMIRI=dev/test_utils/syz2kmiri-stand-in.sh

//! The user program is a script of system calls (`[[user.step]]`). Where a
//! kernel would return to user mode it calls `kern_miri_user_step`, which
//! tells what the program does next: a system call, with its number and
//! arguments, or a page fault of one of its own memory accesses, which the
//! kernel handles before the access is retried.
//!
//! The script's accesses go through the kernel's page table as accesses from
//! user mode: a page that is missing faults, and so does a write to a page
//! that is read-only. They reach a frame that is raw memory, and also one
//! that a kernel allocator announced (`kern_miri_pool_born`).
//!
//! The bytes of a write or a check are text, or hex digits for bytes that are
//! no text; a check can compare under a mask. A value, such as an earlier
//! result, can be written as bytes, and bytes can be read back as a value.
//! An `expect` can bound a result instead of naming it. A result can have a
//! default, for when its call failed, as syzkaller's programs use results.
//!
//! The steps are the same inline in the config, in a file of their own, and
//! converted from a `.syz` program (here by a stand-in for the converter).
//!
//! The kernel here maps the buffer lazily, first read-only and on the next
//! fault writable, and has two system calls that use the user's buffer.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use std::ptr;

use utils::*;

unsafe extern "Rust" {
    fn kern_miri_user_step(prev_ret: usize, out: *mut [usize; 7]) -> usize;
    fn kern_miri_copy_fallible(dst: *mut u8, src: *const u8, len: usize, fault: *mut [usize; 2]) -> usize;
    fn kern_miri_pool_born(ptr: *mut u8, size: usize, align: usize);
}

/// The user buffer, and the frame behind it.
const U: usize = 0x4000_0000;
const A: usize = SRC;
/// The user's second page, 2 MiB on, and the frame behind it.
const U2: usize = U + 0x20_0000;
const B: usize = SRC + 0x20_0000;
const PDPT: usize = PT + 0x1000;
const PD: usize = PT + 0x2000;
const PRESENT: usize = 1;
const WRITABLE: usize = 2;
const USER: usize = 4;
const HUGE: usize = 0x80;

unsafe fn pte(table: usize, index: usize, value: usize) {
    unsafe { ptr::with_exposed_provenance_mut::<usize>(KERNEL + table + index * 8).write(value) };
}

/// Copies between the kernel and the user's memory.
fn copy(dst: *mut u8, src: *const u8, len: usize) {
    let mut fault = [0usize; 2];
    assert_eq!(unsafe { kern_miri_copy_fallible(dst, src, len, &mut fault) }, len);
}

fn main() {
    unsafe {
        kern_miri_alloc_pages(PT, 3);
        kern_miri_retype_pages(PT, 3, TypedKind::PageTable, 8);
        pte(PT, (LINEAR >> 39) & 511, 0x81);
        pte(PT, (U >> 39) & 511, PDPT | PRESENT | WRITABLE | USER);
        pte(PDPT, (U >> 30) & 511, PD | PRESENT | WRITABLE | USER);
        kern_miri_set_root_page_table(PT);
        // The frame of the second page comes from the kernel's page allocator.
        kern_miri_alloc_pages(A, 1);
        kern_miri_alloc_pages(B, 1);
        kern_miri_pool_born(at(LINEAR + B), 0x1000, 0x1000);
        pte(PD, (U2 >> 21) & 511, B | PRESENT | WRITABLE | USER | HUGE);
    }

    let mut faults = Vec::new();
    let mut written = Vec::new();
    let mut ret = 0;
    loop {
        let mut out = [0usize; 7];
        match unsafe { kern_miri_user_step(ret, &mut out) } {
            // A system call.
            0 => {
                let [nr, a0, a1, a2, ..] = out;
                ret = match nr {
                    // mmap: the buffer, not mapped yet.
                    9 => U,
                    // write(fd, buf, len)
                    1 if a0 == 1 => {
                        let mut bytes = vec![0u8; a2];
                        copy(bytes.as_mut_ptr(), at(a1), a2);
                        written.push(String::from_utf8(bytes).unwrap());
                        a2
                    }
                    1 => -9isize as usize,
                    // read(fd, buf, len)
                    0 => {
                        copy(at(a1), b"abc".as_ptr(), a2);
                        a2
                    }
                    // exit
                    60 => break,
                    _ => panic!("system call {nr}"),
                };
            }
            // A page fault of the user program.
            1 => {
                let [addr, write, present, ..] = out;
                faults.push((addr, write, present));
                let writable = if present == 1 { WRITABLE } else { 0 };
                unsafe { pte(PD, (U >> 21) & 511, A | PRESENT | writable | USER | HUGE) };
            }
            event => panic!("event {event}"),
        }
    }
    assert_eq!(faults, [(U, 1, 0), (U, 1, 1)], "missing, then read-only");
    assert_eq!(written, ["hello", "pool", "hell", "po"]);
}
