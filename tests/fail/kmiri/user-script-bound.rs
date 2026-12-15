//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-bound.toml

//! An `expect` of the user script (see user-script) can bound a result
//! instead of naming it: `>= 0` for a file descriptor. A result out of the
//! bound ends the run, as one that differs from an exact `expect` does.

unsafe extern "Rust" {
    fn kern_miri_user_step(prev_ret: usize, out: *mut [usize; 7]) -> usize;
}

fn main() {
    let mut out = [0usize; 7];
    unsafe {
        assert_eq!(kern_miri_user_step(0, &mut out), 0);
        assert_eq!(out[0], 2);
        out = [0; 7]; // no further return registers
        kern_miri_user_step(-2isize as usize, &mut out); //~ ERROR: system call 2 returned -2, expected >= 0
    }
}
