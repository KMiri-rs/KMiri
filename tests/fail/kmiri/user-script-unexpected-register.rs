//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-register.toml

//! A kernel whose system calls return in several registers (Tock's): a list in
//! `expect` checks them in order, and a further register that holds another
//! value than the script expects ends the run, as a wrong return value does
//! (user-script-unexpected-return).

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
        assert_eq!(out[..2], [4, 1]);
        out = [6, 0, 0, 0, 0, 0, 0]; // the further return registers
        kern_miri_user_step(0, &raw mut PC, 128, &mut out); //~ ERROR: returned 6 in register 1, expected 7
    }
}
