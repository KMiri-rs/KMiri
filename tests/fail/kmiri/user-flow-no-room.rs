//@compile-flags: -Zkmiri-toml=dev/test_utils/user-flow-small.toml
//! Too many user programs that are Rust functions (see user-flow-fork) at the
//! same time: KMiri says that the configuration has no room for their stacks. It
//! is no error of the kernel.

#[path = "../../../dev/test_utils/user_flow.rs"]
mod user_flow;
#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use user_flow::*;
use user_step::{UserEntry, UserPosition, kern_miri_user_step, start};

fn program(data: *const u8) {
    exit(start_words(data)[0])
}

fn step(ctx: usize, pos: &mut UserPosition) -> UserEntry {
    let mut why = UserEntry::default();
    unsafe { kern_miri_user_step(ctx, pos, &mut why) }; //~ ERROR: the configuration leaves no room for the stack
    why
}

fn main() {
    for n in 0..40 {
        let why = step(n, &mut start(address_of(program), n));
        assert_eq!(why.words[1], n);
    }
}
