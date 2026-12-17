//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-entry.toml

//! Which of the config's programs a new user context takes: the one whose
//! `entry` is the address that the kernel starts the context at, as the
//! kernel takes that address from the binary it loaded. The order in which
//! the kernel first runs its processes is its scheduler's, and need not be
//! the order of the config. A context that the kernel puts back to the entry
//! of a program (it restarts the process) starts the program again.

unsafe extern "Rust" {
    fn kern_miri_user_step(
        ctx: usize,
        pc: *mut usize,
        prev_ret: usize,
        out: *mut [usize; 7],
    ) -> usize;
}

const ENTRY_A: usize = 0x40_1000;
const ENTRY_B: usize = 0x80_1000;

/// Resumes the user context `ctx` and returns its system call.
fn resume(ctx: usize, pc: &mut usize, ret: usize) -> (usize, usize) {
    let mut out = [0usize; 7];
    assert_eq!(unsafe { kern_miri_user_step(ctx, pc, ret, &mut out) }, 0);
    // The address after the system call instruction, as on x86.
    *pc += 2;
    (out[0], out[1])
}

fn main() {
    // The kernel runs the process of the second program first.
    let (mut b, mut a) = (ENTRY_B, ENTRY_A);
    assert_eq!(resume(7, &mut b, 20), (2, 20));
    assert_eq!(resume(8, &mut a, 10), (1, 10));
    assert_eq!(resume(7, &mut b, 0), (3, 0));
    // It restarts that process: at the entry, with new registers.
    b = ENTRY_B;
    assert_eq!(resume(7, &mut b, 21), (2, 21));
    assert_eq!(resume(7, &mut b, 0), (3, 0));
    assert_eq!(resume(8, &mut a, 0), (60, 0));
    assert_eq!(resume(7, &mut b, 0), (60, 0));
}
