//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-short.toml

//! A system call of the user script (see user-script) that returns another
//! value than the script expects ends the run: the kernel did not do what the
//! test wanted.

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

fn main() {
    let mut out = [0usize; 7];
    unsafe {
        assert_eq!(kern_miri_user_step(0, &raw mut PC, 0, &mut out), 0);
        PC += 2; // past the `syscall` instruction, as on x86
        assert_eq!(out[0], 39);
        out = [0; 7]; // no further return registers
        kern_miri_user_step(0, &raw mut PC, 5, &mut out); //~ ERROR: system call 39 returned 5, expected 7
    }
}
