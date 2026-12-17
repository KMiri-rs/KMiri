//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-load-unnamed.toml

//! A `load` of the user script (see user-script) reads a value for later
//! steps; without a `name` none can use it, which is a mistake in the script.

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
        kern_miri_user_step(0, &raw mut PC, 0, &mut out); //~ ERROR: a `load` has a `size` and a `name`
    }
}
