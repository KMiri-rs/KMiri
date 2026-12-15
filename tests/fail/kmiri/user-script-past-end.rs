//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-short.toml

//! The user script (see user-script) must end with the program's exit: a
//! kernel that returns to user mode after its last step has nothing to run.

unsafe extern "Rust" {
    fn kern_miri_user_step(prev_ret: usize, out: *mut [usize; 7]) -> usize;
}

fn main() {
    let mut out = [0usize; 7];
    unsafe {
        kern_miri_user_step(0, &mut out);
        out = [0; 7]; // no further return registers
        kern_miri_user_step(7, &mut out); //~ ERROR: after the last step of the user script
    }
}
