//@compile-flags: -Zkmiri-toml=dev/test_utils/user-flow.toml

#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;
#[path = "../../../dev/test_utils/user_flow.rs"]
mod user_flow;
use user_flow::*;
use user_step::{next_syscall, start};

unsafe extern "Rust" {
    fn kern_miri_u_alloc(size: usize, align: usize) -> *mut u8;
    fn kern_miri_u_dealloc(ptr: *mut u8, size: usize, align: usize);
}

fn parent(_: *const u8) {
    let p = unsafe { kern_miri_u_alloc(16, 8) };
    fork(move || {
        unsafe { kern_miri_u_dealloc(p, 16, 8) }; //~ ERROR: outside the active user heap
        0
    });
}

fn main() {
    let mut pos = start(address_of(parent), 0);
    assert_eq!(next_syscall(1, &mut pos).0, FORK);
    pos.values = [0; 4];
    next_syscall(2, &mut pos);
}
