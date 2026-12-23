//@compile-flags: -Zkmiri-toml=dev/test_utils/user-flow.toml

//! User programs that are Rust functions (`src/shims/kmiri_user_flow.rs`) fork.
//!
//! The kernel here forks as kernels do: it copies the position of the parent
//! for the child and gives the child the result 0. The program counter that it
//! copies is that of one stop of one program, so KMiri knows whose child it is
//! however late it first runs, and starts the function that the parent named,
//! with the values that the parent had at the fork.

#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

#[path = "../../../dev/test_utils/user_flow.rs"]
mod user_flow;

use user_flow::*;
use user_step::{next_syscall, start};

/// A call that the kernel notes: who made it, its number and two arguments.
type Call = (usize, usize, usize, usize);

/// A kernel with one CPU: `ready` are the contexts that can run, first come
/// first served. `place` says where a new child goes among them, and `fails`
/// which forks fail.
struct Kernel {
    calls: Vec<Call>,
    forks: usize,
    fails: fn(usize) -> bool,
    place: fn(fork: usize, ready: usize) -> usize,
}

impl Kernel {
    fn run(mut self, program: fn(*const u8)) -> Vec<Call> {
        let mut ready = vec![(1, start(address_of(program), 7))];
        let mut next_pid = 2;
        while !ready.is_empty() {
            let (pid, mut pos) = ready.remove(0);
            let (nr, args) = next_syscall(pid, &mut pos);
            self.calls.push((pid, nr, args[0], args[1]));
            pos.values = [0; 4];
            match nr {
                EXIT => continue,
                FORK => {
                    self.forks += 1;
                    if (self.fails)(self.forks) {
                        pos.values[0] = -11isize as usize;
                    } else {
                        let at = (self.place)(self.forks, ready.len()).min(ready.len());
                        ready.insert(at, (next_pid, pos));
                        pos.values[0] = next_pid;
                        next_pid += 1;
                    }
                }
                100 => pos.values[0] = 40 + self.calls.len(),
                _ => {}
            }
            ready.insert(0, (pid, pos));
        }
        self.calls
    }
}

fn kernel(place: fn(usize, usize) -> usize) -> Kernel {
    Kernel { calls: Vec::new(), forks: 0, fails: |_| false, place }
}

/// Forks once; both sides change what was `v` at the fork.
fn once(data: *const u8) {
    assert_eq!(start_words(data)[0], 7);
    let mut v = syscall(100, &[]) as usize;
    let pid = fork(move || {
        let w = v + 1;
        syscall(102, &[w]);
        syscall(103, &[w * 2]);
        3
    });
    v += 1000;
    syscall(101, &[pid as usize, v]);
    exit(0)
}

/// Forks three times at one place in a loop.
fn in_a_loop(_: *const u8) {
    let mut sum = 0;
    for i in 1..=3 {
        sum += i;
        let pid = fork(move || {
            syscall(102, &[i, sum]);
            i
        });
        syscall(101, &[pid as usize]);
    }
    exit(0)
}

/// The first fork fails, the second does not.
fn again(_: *const u8) {
    let first = fork(|| {
        syscall(104, &[]);
        1
    });
    assert_eq!(first, -11);
    let second = fork(|| {
        syscall(105, &[]);
        2
    });
    syscall(101, &[second as usize]);
    exit(0)
}

fn main() {
    // The child runs at once, before the fork returns in the parent; and only
    // when the parent has exited.
    let child = [(2, 102, 42, 0), (2, 103, 84, 0), (2, EXIT, 3, 0)];
    let parent = [(1, 101, 2, 1041), (1, EXIT, 0, 0)];
    let start = [(1, 100, 0, 0), (1, FORK, 0, 0)];
    let calls = kernel(|_, ready| ready).run(once);
    assert_eq!(calls, [&start[..], &parent, &child].concat());

    // Three children of one line of the program, which first run in the order
    // 3, 1, 2, when the parent has exited.
    let calls = kernel(|fork, _| [0, 1, 0][fork - 1]).run(in_a_loop);
    let children: Vec<Call> = calls.iter().copied().filter(|c| c.0 != 1).collect();
    assert_eq!(
        children,
        [
            (4, 102, 3, 6),
            (4, EXIT, 3, 0),
            (2, 102, 1, 1),
            (2, EXIT, 1, 0),
            (3, 102, 2, 3),
            (3, EXIT, 2, 0),
        ]
    );
    let parents: Vec<Call> = calls.iter().copied().filter(|c| c.0 == 1 && c.1 == 101).collect();
    assert_eq!(parents, [(1, 101, 2, 0), (1, 101, 3, 0), (1, 101, 4, 0)]);

    // What the failed fork named is gone.
    let calls = Kernel { fails: |fork| fork == 1, ..kernel(|_, ready| ready) }.run(again);
    assert_eq!(
        calls,
        [
            (1, FORK, 0, 0),
            (1, FORK, 0, 0),
            (1, 101, 2, 0),
            (1, EXIT, 0, 0),
            (2, 105, 0, 0),
            (2, EXIT, 2, 0),
        ]
    );
}
