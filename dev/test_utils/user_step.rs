//! `kern_miri_user_step`, the user registers it works on, and the kinds of
//! what the user program does next.

#![allow(dead_code)]

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct UserRegs {
    pub pc: usize,
    pub sp: usize,
    pub tls: usize,
    pub nr: usize,
    pub args: [usize; 6],
    pub ret: [usize; 4],
}

unsafe extern "Rust" {
    pub fn kern_miri_user_step(ctx: usize, regs: *mut UserRegs, out: *mut usize) -> usize;
}

pub const SYSCALL: usize = 0;
pub const PAGE_FAULT: usize = 1;
pub const RAN: usize = 2;
pub const ACCESS: usize = 3;

/// The registers of a program that the kernel starts at `pc`, with `ret` in
/// the first register.
pub fn start_regs(pc: usize, ret: usize) -> UserRegs {
    UserRegs { pc, ret: [ret, 0, 0, 0], ..UserRegs::default() }
}

/// Resumes the user context `ctx`; `out` is for the kinds that use it.
pub fn user_step(ctx: usize, regs: &mut UserRegs, out: &mut [usize; 3]) -> usize {
    unsafe { kern_miri_user_step(ctx, regs, out.as_mut_ptr()) }
}

/// Resumes the user context `ctx`, whose program makes a system call next.
pub fn next_syscall(ctx: usize, regs: &mut UserRegs) {
    assert_eq!(user_step(ctx, regs, &mut [0; 3]), SYSCALL);
}
