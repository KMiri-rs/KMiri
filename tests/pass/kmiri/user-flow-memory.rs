//@compile-flags: -Zkmiri-toml=dev/test_utils/user-flow.toml -Zmiri-permissive-provenance

//! The accesses to user memory of a user program that is a Rust function (see
//! user-flow-fork) go through the kernel's page table with the rights of user
//! mode (see user-script): the kernel here maps the page when the program
//! first reads it, and makes it writable when the program first writes it. The
//! access that faulted is made again, and the program notices nothing.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/user_flow.rs"]
mod user_flow;
#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use std::ptr;

use user_flow::*;
use user_step::{PAGE_FAULT, SYSCALL, UserEntry, start, user_step};
use utils::*;

unsafe extern "Rust" {
    fn kern_miri_pool_born(ptr: *mut u8, size: usize, align: usize);
}

const U: usize = 0x4000_0000;
const A: usize = SRC;
const PDPT: usize = PT + 0x1000;
const PD: usize = PT + 0x2000;
const PRESENT: usize = 1;
const WRITABLE: usize = 2;
const USER: usize = 4;
const HUGE: usize = 0x80;

unsafe fn pte(table: usize, index: usize, value: usize) {
    unsafe { ptr::with_exposed_provenance_mut::<usize>(KERNEL + table + index * 8).write(value) };
}

fn program(data: *const u8) {
    let words = UPtr::<u32>::new(start_words(data)[0]);
    assert_eq!(words.load(), 0);
    words.at(1).store(7);
    assert_eq!(words.at(1).load(), 7);
    assert_eq!(words.compare_exchange(0, 3), 0);
    assert_eq!(words.compare_exchange(0, 4), 3);
    words.at(2).atomic_store(9);
    assert_eq!(UPtr::<[u32; 4]>::new(words.0).load(), [3, 7, 9, 0]);
    exit(words.at(2).atomic_load() as usize)
}

fn main() {
    unsafe {
        kern_miri_alloc_pages(PT, 3);
        kern_miri_pool_born(at(KERNEL + PT), 3 * 0x1000, 0x1000);
        pte(PT, (LINEAR >> 39) & 511, 0x81);
        pte(PT, (U >> 39) & 511, PDPT | PRESENT | WRITABLE | USER);
        pte(PDPT, (U >> 30) & 511, PD | PRESENT | WRITABLE | USER);
        kern_miri_set_root_page_table(PT);
        kern_miri_alloc_pages(A, 1);
    }
    let mut pos = start(address_of(program), U);
    let mut why = UserEntry::default();
    let mut faults = Vec::new();
    loop {
        match user_step(0, &mut pos, &mut why) {
            SYSCALL => break,
            PAGE_FAULT => {
                let fault = [why.words[0], why.words[1], why.words[2]];
                faults.push(fault);
                let writable = if fault[2] == 1 { WRITABLE } else { 0 };
                unsafe { pte(PD, (U >> 21) & 511, A | PRESENT | writable | USER | HUGE) };
            }
            event => panic!("event {event}"),
        }
    }
    assert_eq!((why.words[0], why.words[1]), (EXIT, 9));
    assert_eq!(faults, [[U, 0, 0], [U + 4, 1, 1]], "missing, then read-only");
}
