//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-run-periodic.toml -Zmiri-permissive-provenance

//! A `run` step of the user script (see user-script-run) is cut short by each
//! interrupt, as a program computing on hardware is: the local APIC timer,
//! periodic every millisecond, interrupts a program computing for 3 ms three
//! times, not once for the whole span. `kern_miri_user_step` returns 2 at each
//! interrupt, and the program computes for what is left when the kernel
//! returns to it.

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
    write(LVT_TIMER, u32::from(VECTOR) | LVT_PERIODIC);
    write(DIVIDE, DIVIDE_BY_1);
    write(INITIAL_COUNT, 1_000_000);

    let mut ran = 0;
    loop {
        let mut out = [0usize; 7];
        match unsafe { kern_miri_user_step(0, &raw mut PC, 0, &mut out) } {
            0 => {
                assert_eq!(out[0], 60);
                break;
            }
            // The program ran: back in user mode, where interrupts are on.
            2 => {
                ran += 1;
                IN_USER.store(true, Ordering::SeqCst);
                irq::enable();
                irq::disable();
                IN_USER.store(false, Ordering::SeqCst);
            }
            event => panic!("event {event}"),
        }
    }
    // An interrupt at 1, 2 and 3 ms of the program's time, then the little
    // the kernel took in between.
    assert_eq!(FROM_USER.load(Ordering::SeqCst), 3, "the periodic timer, every millisecond");
    assert_eq!(ran, 4);
}
