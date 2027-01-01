//@compile-flags: -Zkmiri-toml=dev/test_utils/user-flow.toml

#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;
#[path = "../../../dev/test_utils/user_flow.rs"]
mod user_flow;
use user_flow::*;
use user_step::{next_syscall, start};

unsafe extern "Rust" {
    fn kern_miri_u_active() -> bool;
    fn kern_miri_u_alloc(size: usize, align: usize) -> *mut u8;
    fn kern_miri_u_dealloc(ptr: *mut u8, size: usize, align: usize);
}

fn program(_: *const u8) {
    unsafe {
        assert!(kern_miri_u_active());
        let p = kern_miri_u_alloc(32, 16);
        assert_eq!(p.addr() % 16, 0);
        p.write(42);
        syscall(123, &[]);
        assert_eq!(p.read(), 42);
        kern_miri_u_dealloc(p, 32, 16);
    }
    exit(0)
}

fn main() {
    assert!(!unsafe { kern_miri_u_active() });
    let mut pos = start(address_of(program), 7);
    assert_eq!(next_syscall(1, &mut pos).0, 123);
    assert!(!unsafe { kern_miri_u_active() });
    assert_eq!(next_syscall(1, &mut pos).0, EXIT);
}
