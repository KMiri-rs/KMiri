//@compile-flags: -Zkmiri-toml=dev/test_utils/user-flow.toml

//! The kernel cannot make the system calls of user programs (see user-flow-fork).

unsafe extern "Rust" {
    fn kern_miri_u_call(nr: usize, args: *const usize, ret: *mut usize);
}

fn main() {
    let mut ret = [0; 4];
    unsafe { kern_miri_u_call(100, [0; 6].as_ptr(), ret.as_mut_ptr()) }; //~ ERROR: is for user programs, but the kernel calls it
}
