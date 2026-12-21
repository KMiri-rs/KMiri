//@compile-flags: -Zkmiri-toml=dev/test_utils/user-step-registers.toml -Zmiri-permissive-provenance

//! Which of the user registers and of `out` `kern_miri_user_step` reads: only
//! those that the program's step takes, so the kernel need not have set the
//! others; here they are uninitialized, which a read would report. And which
//! it writes: the program counter, and the number and arguments of a system
//! call.

#[path = "../../../dev/test_utils/user_step.rs"]
mod user_step;

use std::mem::MaybeUninit;

use user_step::*;

const M: usize = 0x200_0000;

fn main() {
    let mut regs = MaybeUninit::<UserRegs>::uninit();
    let mut out = MaybeUninit::<[usize; 3]>::uninit();
    let (r, o) = (regs.as_mut_ptr(), out.as_mut_ptr().cast::<usize>());
    unsafe {
        // The program starts: with its program counter and what is in `ret`.
        (*r).pc = 0x40_1000;
        (*r).ret = [1, M, 77, 4];
        assert_eq!(kern_miri_user_step(1, r, o), ACCESS);
        assert_eq!(o.cast::<[usize; 3]>().read(), [M, 2, 1]);

        // It goes on after an access: with the answer in `out[0]`.
        let pc = (*r).pc;
        regs = MaybeUninit::uninit();
        out = MaybeUninit::uninit();
        let (r, o) = (regs.as_mut_ptr(), out.as_mut_ptr().cast::<usize>());
        (*r).pc = pc;
        o.write(1);
        assert_eq!(kern_miri_user_step(1, r, o), SYSCALL);
        assert_eq!(((*r).nr, (*r).args), (4, [77, 0, 0, 0, 0, 0]));

        // It goes on after a system call: with the result in `ret`.
        let pc = (*r).pc;
        regs = MaybeUninit::uninit();
        out = MaybeUninit::uninit();
        let (r, o) = (regs.as_mut_ptr(), out.as_mut_ptr().cast::<usize>());
        (*r).pc = pc;
        (*r).ret = [0; 4];
        assert_eq!(kern_miri_user_step(1, r, o), SYSCALL);
        assert_eq!((*r).nr, 60);
        assert_eq!((*r).ret, [0; 4]);
    }
}
