//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-short.toml

//! A system call of the user script (see user-script) that returns another
//! value than the script expects ends the run: the kernel did not do what the
//! test wanted.

unsafe extern "Rust" {
    fn kern_miri_user_step(prev_ret: usize, out: *mut [usize; 7]) -> usize;
}

fn main() {
    let mut out = [0usize; 7];
    unsafe {
        assert_eq!(kern_miri_user_step(0, &mut out), 0);
        assert_eq!(out[0], 39);
        out = [0; 7]; // no further return registers
        kern_miri_user_step(5, &mut out); //~ ERROR: system call 39 returned 5, expected 7
    }
}
