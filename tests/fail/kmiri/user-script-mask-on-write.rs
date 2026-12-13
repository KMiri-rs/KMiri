//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-mask-on-write.toml

//! A `mask` of the user script (see user-script) says which bits a `check`
//! compares; on a `write` it is a mistake in the script.

unsafe extern "Rust" {
    fn kern_miri_user_step(prev_ret: usize, out: *mut [usize; 7]) -> usize;
}

fn main() {
    let mut out = [0usize; 7];
    unsafe {
        kern_miri_user_step(0, &mut out); //~ ERROR: `mask` belongs to a `check`
    }
}
