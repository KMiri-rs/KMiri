//@compile-flags: -Zkmiri-toml=dev/test_utils/smp2-paging.toml -Zmiri-permissive-provenance
//! Every CPU has its own root page table. CPU 1 starts with the root of the
//! CPU that started it and then sets another one; from then on the same
//! virtual address is another frame on each CPU.
//!
//! Root 0 maps user address U onto frame A, root 1 maps it onto frame B. Both
//! map the window at `LINEAR`, where CPU 1 has its stack.

#[path = "../../../dev/test_utils/smp.rs"]
mod smp;
#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use std::hint::spin_loop;
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};

use utils::*;

unsafe extern "Rust" {
    fn kern_miri_get_root_page_table() -> usize;
    fn kern_miri_copy_fallible(dst: *mut u8, src: *const u8, len: usize, fault: *mut [usize; 2]) -> usize;
}

const U: usize = 0x4000_0000;
const A: usize = SRC;
const B: usize = SRC + 0x20_0000;
const ROOT0: usize = PT;
const ROOT1: usize = PT + 0x3000;
const PRESENT: usize = 1;
const WRITABLE: usize = 2;
const HUGE: usize = 0x80;
/// CPU 1 runs on a stack in the window at `LINEAR`.
const CPU1_STACK_END: usize = LINEAR + 0x0620_0000;

/// The steps of the two CPUs, in turn.
static STEP: AtomicUsize = AtomicUsize::new(0);

unsafe fn pte(table: usize, index: usize, value: usize) {
    ptr::with_exposed_provenance_mut::<usize>(KERNEL + table + index * 8).write(value);
}

/// A root at `root` (with the two tables after it) that maps the 2 MiB at U
/// onto the 2 MiB at `frame`, and the window at `LINEAR` as `prepare_paging` does.
unsafe fn build(root: usize, frame: usize) {
    let (pdpt, pd) = (root + 0x1000, root + 0x2000);
    pte(root, (LINEAR >> 39) & 511, 0x81);
    pte(root, (U >> 39) & 511, pdpt | PRESENT | WRITABLE);
    pte(pdpt, (U >> 30) & 511, pd | PRESENT | WRITABLE);
    pte(pd, (U >> 21) & 511, frame | PRESENT | WRITABLE | HUGE);
}

fn read() -> u8 {
    let (mut byte, mut fault) = (0u8, [0usize; 2]);
    assert_eq!(unsafe { kern_miri_copy_fallible(&mut byte, at(U), 1, &mut fault) }, 1);
    byte
}

fn write(byte: u8) {
    let mut fault = [0usize; 2];
    assert_eq!(unsafe { kern_miri_copy_fallible(at(U), &byte, 1, &mut fault) }, 1);
}

fn wait_for(step: usize) {
    while STEP.load(Ordering::Acquire) != step {
        spin_loop();
    }
}

fn entry(_: usize) {
    unsafe {
        // A CPU starts with the root of the CPU that started it.
        assert_eq!(kern_miri_get_root_page_table(), ROOT0);
        assert_eq!(read(), 0xa0);
        kern_miri_set_root_page_table(ROOT1);
        assert_eq!(kern_miri_get_root_page_table(), ROOT1);
    }
    assert_eq!(read(), 0xb0);
    write(0xb1);
    STEP.store(1, Ordering::Release);
    wait_for(2);
    // CPU 0 wrote frame A.
    assert_eq!(read(), 0xb1);
    STEP.store(3, Ordering::Release);
}

fn main() {
    unsafe {
        kern_miri_alloc_pages(PT, 6);
        kern_miri_retype_pages(PT, 6, TypedKind::PageTable, 8);
        build(ROOT0, A);
        build(ROOT1, B);
        kern_miri_alloc_pages(A, 1);
        kern_miri_alloc_pages(B, 1);
        kern_miri_write_bytes(A, &0xa0u8, 1);
        kern_miri_write_bytes(B, &0xb0u8, 1);
        kern_miri_set_root_page_table(ROOT0);
    }
    assert_eq!(read(), 0xa0);
    smp::start_with_stack(1, entry, 0, CPU1_STACK_END);
    wait_for(1);
    // CPU 1 set its own root and wrote frame B.
    assert_eq!(unsafe { kern_miri_get_root_page_table() }, ROOT0);
    assert_eq!(read(), 0xa0);
    write(0xa1);
    STEP.store(2, Ordering::Release);
    wait_for(3);
    assert_eq!(read(), 0xa1);
}
