//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-short.toml

//! The user script (see user-script) must end with the program's exit: a
//! kernel that returns to user mode after its last step has nothing to run.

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
        kern_miri_user_step(0, &raw mut PC, 0, &mut out);
        PC += 2; // past the `syscall` instruction, as on x86
        out = [0; 7]; // no further return registers
        kern_miri_user_step(0, &raw mut PC, 7, &mut out); //~ ERROR: after the last step of the user script
    }
}
