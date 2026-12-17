//@compile-flags: -Zkmiri-toml=dev/test_utils/user-script-branch.toml

//! The steps branch on what the kernel returned (see user-script): a check
//! with `else` goes on at another step when it fails, and `then` goes on at
//! another step after one. Here the program calls the kernel until it counts
//! 3, with a nap (another call) between the tries, and then exits.

unsafe extern "Rust" {
    fn kern_miri_user_step(
        ctx: usize,
        pc: *mut usize,
        prev_ret: usize,
        out: *mut [usize; 7],
    ) -> usize;
}

fn main() {
    let (mut pc, mut ret) = (0x40_1000, 0);
    let mut count = 0;
    let mut calls = Vec::new();
    loop {
        let mut out = [0usize; 7];
        assert_eq!(unsafe { kern_miri_user_step(1, &mut pc, ret, &mut out) }, 0);
        // The address after the system call instruction, as on x86.
        pc += 2;
        let [nr, a0, ..] = out;
        calls.push((nr, a0));
        ret = match nr {
            60 => break,
            101 => {
                count += 1;
                count
            }
            _ => 0,
        };
    }
    assert_eq!(calls, [(101, 0), (35, 0), (101, 0), (35, 0), (101, 0), (102, 3), (60, 0)]);
}
