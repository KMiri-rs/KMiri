//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-run-clint.toml -Zmiri-permissive-provenance

//! A `run` step of the user script (see user-script-run) on a machine with a
//! CLINT (RISC-V), whose time is in ticks of `mtime`: 10 MHz on QEMU's
//! `virt`, so half a millisecond is 5000 ticks. The timer, set a millisecond
//! ahead, fires in the program's second run (2 ms), not in its first, and
//! cuts that run in two.

#[path = "../../../dev/test_utils/clint.rs"]
mod clint;
#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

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

/// The CPU is in user mode.
static IN_USER: AtomicBool = AtomicBool::new(false);
/// The timer interrupts that arrived in user mode.
static FROM_USER: AtomicUsize = AtomicUsize::new(0);

extern "Rust" fn entry(vector: u8) {
    assert_eq!(vector, clint::TIMER);
    assert!(IN_USER.load(Ordering::SeqCst), "the timer fired in kernel mode");
    FROM_USER.fetch_add(1, Ordering::SeqCst);
    clint::set_mtimecmp(0, u64::MAX);
}

fn main() {
    irq::register_entry(entry);
    let start = clint::mtime();
    clint::set_mtimecmp(0, start + 10_000);

    let (mut ret, mut ran) = (0, 0);
    loop {
        let mut out = [0usize; 7];
        match unsafe { kern_miri_user_step(0, &raw mut PC, ret, &mut out) } {
            0 if out[0] == 39 => {
                // Past the `ecall`, as a RISC-V kernel moves the program counter.
                unsafe { PC += 4 };
                ret = 7;
                let elapsed = clint::mtime() - start;
                assert!((5_000..10_000).contains(&elapsed), "{elapsed} ticks");
                assert_eq!(FROM_USER.load(Ordering::SeqCst), 0, "half a millisecond");
            }
            0 => break,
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
    assert_eq!(ran, 3);
    assert_eq!(FROM_USER.load(Ordering::SeqCst), 1, "the timer, once");
    assert!(clint::mtime() - start >= 25_000);
}
