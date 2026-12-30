//@compile-flags: -Zkmiri-toml=dev/test_utils/user-flow.toml

#![feature(thread_local)]

#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;
#[path = "../../../dev/test_utils/user_flow.rs"]
mod user_flow;
use user_flow::*;
use user_step::{next_syscall, start};

#[thread_local]
static ERRNO: std::cell::Cell<i32> = std::cell::Cell::new(0);

fn parent(_: *const u8) {
    ERRNO.set(9);
    fork(|| {
        assert_eq!(ERRNO.get(), 0);
        ERRNO.set(14);
        0
    });
    assert_eq!(ERRNO.get(), 9);
    exit(0)
}

fn main() {
    let mut pos = start(address_of(parent), 0);
    assert_eq!(next_syscall(1, &mut pos).0, FORK);
    let mut child = pos;
    child.values = [0; 4];
    assert_eq!(next_syscall(2, &mut child).0, EXIT);
    pos.values[0] = 2;
    assert_eq!(next_syscall(1, &mut pos).0, EXIT);
    assert_eq!(ERRNO.get(), 0);
}
