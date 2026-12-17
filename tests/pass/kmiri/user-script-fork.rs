//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-fork.toml

//! Several user contexts take the steps of the user programs (see
//! user-script). KMiri keeps a program's place in its steps where a program
//! has it, in the program counter of its user context, which the kernel hands
//! to `kern_miri_user_step` and gets back.
//!
//! So a fork needs no word to KMiri. The kernel here forks as kernels do: it
//! copies the registers of the parent for the child and gives the child the
//! result 0. The child arrives with the parent's program counter and takes
//! the steps that the step of the fork names (`child`), with the values the
//! parent had when it forked; the parent goes on with its own. That holds
//! when the child runs before the fork returns in the parent, when a child
//! forks, and when two children take the same steps.
//!
//! A context that arrives with a program counter that is not KMiri's is new
//! (the kernel loaded another program: it takes the second program of the
//! config) or is one the kernel called back into, which goes on.

use std::collections::VecDeque;

unsafe extern "Rust" {
    fn kern_miri_user_step(
        ctx: usize,
        pc: *mut usize,
        prev_ret: usize,
        out: *mut [usize; 7],
    ) -> usize;
}

/// The registers the kernel keeps for a user context.
#[derive(Clone, Copy)]
struct Regs {
    pc: usize,
    ret: usize,
}

/// Where the kernel loads a program: no program counter of KMiri's.
const ENTRY: usize = 0x40_1000;
/// A function of the second program that the kernel calls back into.
const CALLBACK: usize = 0x40_2000;

fn main() {
    // The contexts that are ready to run, by pid. The second program starts
    // with 7 in its first register.
    let mut ready = VecDeque::from([(1, Regs { pc: ENTRY, ret: 0 })]);
    let second = 50;
    ready.push_back((second, Regs { pc: ENTRY, ret: 7 }));
    let mut next_pid = 2;
    let mut calls = Vec::new();
    while let Some((pid, mut regs)) = ready.pop_front() {
        let mut out = [0usize; 7];
        assert_eq!(unsafe { kern_miri_user_step(pid, &mut regs.pc, regs.ret, &mut out) }, 0);
        // The address after the system call instruction, as on x86.
        regs.pc += 2;
        let [nr, a0, a1, a2, ..] = out;
        calls.push((pid, nr, a0, a1, a2));
        match nr {
            // exit
            60 => continue,
            // fork: the child is a copy of the parent's registers, with the
            // result 0. It runs first, before the fork returns in the parent.
            57 => {
                let child = next_pid;
                next_pid += 1;
                ready.push_front((child, Regs { ret: 0, ..regs }));
                regs.ret = child;
            }
            100 => regs.ret = 40 + calls.len(),
            // The kernel calls back into the program: it resumes at an
            // address of the kernel's choosing.
            200 => {
                regs.ret = 9;
                regs.pc = CALLBACK;
            }
            _ => regs.ret = 0,
        }
        ready.push_back((pid, regs));
    }
    // The parent is 1; its children are 2 and 4, and theirs 3 and 5.
    let of = |pid| {
        calls.iter().filter(|c| c.0 == pid).map(|c| (c.1, c.2, c.3, c.4)).collect::<Vec<_>>()
    };
    // What the parent's two calls of 100 returned.
    let (v, w) = (41, 46);
    assert_eq!(
        of(1),
        [(100, 0, 0, 0), (57, 0, 0, 0), (100, 0, 0, 0), (57, 0, 0, 0), (101, 2, 4, w), (60, 0, 0, 0)]
    );
    // `pid` in a child is what it was in the parent at the fork: the result
    // of the first fork is 0 in the first child, and 2 by the second fork.
    for (child, pid, grandchild) in [(2, 0, 3), (4, 2, 5)] {
        assert_eq!(of(child), [(102, v + 1, pid, 0), (57, 0, 0, 0), (60, 0, 0, 0)]);
        assert_eq!(of(grandchild), [(103, v + 2, 0, 0), (60, 0, 0, 0)]);
    }
    assert_eq!(of(second), [(200, 7, 0, 0), (201, 9, 0, 0), (60, 0, 0, 0)]);
}
