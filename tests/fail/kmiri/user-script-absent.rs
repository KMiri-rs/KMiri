//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml

//! A kernel that enters user mode needs a user program: without a
//! `[[user.step]]` script (see user-script) there is none.

unsafe extern "Rust" {
    fn kern_miri_user_step(prev_ret: usize, out: *mut [usize; 7]) -> usize;
}

fn main() {
    let mut out = [0usize; 7];
    unsafe { kern_miri_user_step(0, &mut out) }; //~ ERROR: has no `[[user.step]]` script
}
