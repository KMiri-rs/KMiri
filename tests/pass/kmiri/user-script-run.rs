//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-run.toml -Zmiri-permissive-provenance

//! A user program of the user script (see user-script) can run for a while
//! (`run = "<nanoseconds>"`): the machine's time moves on, and
//! `kern_miri_user_step` returns 2. The CPU was in user mode with interrupts
//! on all that time, so the kernel lets the interrupts that became pending in,
//! as interrupts from user mode: here the local APIC timer, set to 1 ms before
//! the program starts, fires during the program's first 2 ms. The interrupt
//! takes the CPU out of the program (2 is returned at 1 ms); the program
//! computes for the other millisecond when the kernel returns to it.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/lapic.rs"]
mod lapic;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use lapic::*;

unsafe extern "Rust" {
    fn kern_miri_user_step(
        ctx: usize,
        pc: *mut usize,
        prev_ret: usize,
        out: *mut [usize; 7],
    ) -> usize;
}

/// The program counter of the user context, where KMiri keeps the program's place in its steps.
static mut PC: usize = 0;

const VECTOR: u8 = 0x40;
/// The CPU is in user mode.
static IN_USER: AtomicBool = AtomicBool::new(false);
/// The timer interrupts that arrived in user mode.
static FROM_USER: AtomicUsize = AtomicUsize::new(0);

extern "Rust" fn entry(vector: u8) {
    assert_eq!(vector, VECTOR);
    assert!(IN_USER.load(Ordering::SeqCst), "the timer fired in kernel mode");
    FROM_USER.fetch_add(1, Ordering::SeqCst);
}

fn main() {
    unsafe { utils::prepare_paging() };
    irq::register_entry(entry);
    irq::disable();
    write(SVR, 0xff | SVR_ENABLE);
    write(LVT_TIMER, VECTOR.into());
    write(DIVIDE, DIVIDE_BY_1);
    write(INITIAL_COUNT, 1_000_000);

    let (mut ret, mut ran) = (0, 0);
    loop {
        let mut out = [0usize; 7];
        match unsafe { kern_miri_user_step(0, &raw mut PC, ret, &mut out) } {
            0 if out[0] == 39 => {
                // Past the `syscall` instruction, as on x86.
                unsafe { PC += 2 };
                ret = 7;
            }
            0 => break,
            // The program ran: back in user mode, where interrupts are on.
            2 => {
                ran += 1;
                IN_USER.store(true, Ordering::SeqCst);
                irq::enable();
                irq::disable();
                IN_USER.store(false, Ordering::SeqCst);
                assert_eq!(FROM_USER.load(Ordering::SeqCst), 1, "the one-shot timer, once");
            }
            event => panic!("event {event}"),
        }
    }
    assert_eq!(ran, 3);
    assert_eq!(read(CURRENT_COUNT), 0);
}
