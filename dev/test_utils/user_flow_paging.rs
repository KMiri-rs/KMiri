//! Two CPUs that run user programs (`user_flow.rs`) on the page table of
//! `tlb_util.rs`: user page `i` is mapped with `map_user`, onto the frames
//! `A` and `B`, which are untyped pages and hold zeros.

#![allow(dead_code)]

use std::hint::spin_loop;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};

use super::smp;
use super::tlb::*;
use super::user_flow::{EXIT, address_of, syscall};
use super::user_step::{PAGE_FAULT, SYSCALL, UserEntry, start, user_step};
use super::utils::{self, KERNEL, LINEAR, PT, at};

unsafe extern "Rust" {
    fn kern_miri_atomic_load_u32(ptr: *const u32, fault: *mut [usize; 2]) -> u32;
    fn kern_miri_atomic_cmpxchg_u32(
        ptr: *mut u32,
        old_val: u32,
        new_val: u32,
        fault: *mut [usize; 2],
    ) -> u32;
}

const USER: usize = 4;
/// CPU 1 runs on a stack in the window at `LINEAR`.
const CPU1_STACK_END: usize = LINEAR + 0x0620_0000;

/// What the kernel reads and writes for the programs, with plain accesses.
static mut DATA: [u32; 5] = [0; 5];
/// Set with `tell`. Orders nothing.
static TOLD: AtomicBool = AtomicBool::new(false);

/// The system calls.
const READ: usize = 1;
const WRITE: usize = 2;

/// The kernel reads `DATA[i]` for the program.
#[track_caller]
pub fn read_data(i: usize) -> usize {
    syscall(READ, &[i]) as usize
}

/// The kernel writes `DATA[i]` for the program.
#[track_caller]
pub fn write_data(i: usize, value: usize) {
    syscall(WRITE, &[i, value]);
}

pub fn prepare_user() {
    unsafe {
        prepare();
        for (table, index) in [(PT, U >> 39), (PT + PAGE, U >> 30), (PT + 2 * PAGE, U >> 21)] {
            let entry =
                ptr::with_exposed_provenance_mut::<usize>(KERNEL + table + (index & 511) * 8);
            entry.write(entry.read() | USER);
        }
        utils::zero_frames(A, 1);
        utils::zero_frames(B, 1);
    }
}

/// Maps user page `page` to `frame`, writable. Flushes nothing.
pub fn map_user(page: usize, frame: usize) {
    unsafe { map(page, frame | PRESENT | WRITABLE | USER) };
}

/// Word `i` of `frame` through the kernel's mapping of physical memory.
pub fn word(frame: usize, i: usize) -> *mut u32 {
    at(LINEAR + frame + 4 * i).cast()
}

/// The kernel loads `ptr`.
pub fn load(ptr: *const u32) -> u32 {
    unsafe { kern_miri_atomic_load_u32(ptr, ptr::null_mut()) }
}

/// The kernel replaces `old` at `ptr`, which is there, with `new`.
pub fn replace(ptr: *mut u32, old: u32, new: u32) {
    assert_eq!(unsafe { kern_miri_atomic_cmpxchg_u32(ptr, old, new, ptr::null_mut()) }, old);
}

/// The kernel writes `DATA[i]`.
pub fn set(i: usize, value: u32) {
    unsafe { DATA[i] = value };
}

/// The kernel reads `DATA[i]`.
pub fn get(i: usize) -> u32 {
    unsafe { DATA[i] }
}

/// Runs `program` in the user context `ctx` to its exit.
pub fn run(ctx: usize, program: fn(*const u8)) {
    let mut pos = start(address_of(program), 0);
    let mut why = UserEntry::default();
    loop {
        match user_step(ctx, &mut pos, &mut why) {
            SYSCALL => {}
            PAGE_FAULT => panic!("page fault at {:#x}", why.words[0]),
            event => panic!("event {event}"),
        }
        let [nr, i, value, ..] = why.words;
        match nr {
            EXIT => return assert_eq!(i, 0),
            READ => pos.values[0] = get(i) as usize,
            WRITE => set(i, value as u32),
            _ => unreachable!(),
        }
    }
}

pub fn start_cpu1(func: fn(usize)) {
    smp::start_with_stack(1, func, 0, CPU1_STACK_END);
}

/// Lets the other CPU go on from `wait_told`, without an order to anything.
pub fn tell() {
    TOLD.store(true, Ordering::Relaxed);
}

pub fn wait_told() {
    while !TOLD.load(Ordering::Relaxed) {
        spin_loop();
    }
}
