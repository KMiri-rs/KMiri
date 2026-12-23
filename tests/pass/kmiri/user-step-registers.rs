//@compile-flags: -Zkmiri-toml=dev/test_utils/user-step-registers.toml -Zmiri-permissive-provenance

//! Which words of `pos` and `why` `kern_miri_user_step` reads: only those that
//! the program's step takes, so the kernel need not have set the others; here
//! they are uninitialized, which a read would report. And which it writes: the
//! program counter, and all of `why`.

#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use std::mem::MaybeUninit;

use user_step::*;

const M: usize = 0x200_0000;

fn main() {
    let mut pos = MaybeUninit::<UserPosition>::uninit();
    let mut why = MaybeUninit::<UserEntry>::uninit();
    let (p, w) = (pos.as_mut_ptr(), why.as_mut_ptr());
    unsafe {
        // The program starts: with its program counter and its values.
        (*p).pc = 0x40_1000;
        (*p).values = [1, M, 77, 4];
        kern_miri_user_step(1, p, w);
        assert_eq!(((*w).kind, (*w).words), (ACCESS, [M, 2, 1, 0, 0, 0, 0]));

        // It goes on after an access: with the answer.
        let pc = (*p).pc;
        pos = MaybeUninit::uninit();
        why = MaybeUninit::uninit();
        let (p, w) = (pos.as_mut_ptr(), why.as_mut_ptr());
        (*p).pc = pc;
        (*w).words[3] = 1;
        kern_miri_user_step(1, p, w);
        assert_eq!(((*w).kind, (*w).words), (SYSCALL, [4, 77, 0, 0, 0, 0, 0]));

        // It goes on after a system call: with the results.
        let pc = (*p).pc;
        pos = MaybeUninit::uninit();
        why = MaybeUninit::uninit();
        let (p, w) = (pos.as_mut_ptr(), why.as_mut_ptr());
        (*p).pc = pc;
        (*p).values = [0; 4];
        kern_miri_user_step(1, p, w);
        assert_eq!(((*w).kind, (*w).words), (SYSCALL, [60, 0, 0, 0, 0, 0, 0]));
        assert_eq!((*p).values, [0; 4]);
    }
}
