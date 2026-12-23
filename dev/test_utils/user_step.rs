//! `kern_miri_user_step`, the two things that pass between the kernel and a user
//! program, and the kinds of reasons for which the program enters the kernel.

#![allow(dead_code)]

/// Where the program goes on.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct UserPosition {
    pub pc: usize,
    pub sp: usize,
    pub tls: usize,
    pub values: [usize; 4],
}

/// Why the program entered the kernel.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct UserEntry {
    pub kind: usize,
    pub words: [usize; 7],
}

unsafe extern "Rust" {
    pub fn kern_miri_user_step(ctx: usize, pos: *mut UserPosition, why: *mut UserEntry);
}

pub const SYSCALL: usize = 0;
pub const PAGE_FAULT: usize = 1;
/// The words are the arguments of the interrupt entry (`irq.rs`).
pub const INTERRUPT: usize = 2;
pub const ACCESS: usize = 3;

/// Where a program that the kernel starts at `pc` goes on, with `value` as the
/// first of the values it starts with.
pub fn start(pc: usize, value: usize) -> UserPosition {
    UserPosition { pc, values: [value, 0, 0, 0], ..UserPosition::default() }
}

/// Resumes the user context `ctx`, and returns the kind of `why`.
pub fn user_step(ctx: usize, pos: &mut UserPosition, why: &mut UserEntry) -> usize {
    unsafe { kern_miri_user_step(ctx, pos, why) };
    why.kind
}

/// Resumes the user context `ctx`, whose program makes a system call next:
/// returns its number and its arguments.
pub fn next_syscall(ctx: usize, pos: &mut UserPosition) -> (usize, [usize; 6]) {
    let mut why = UserEntry::default();
    assert_eq!(user_step(ctx, pos, &mut why), SYSCALL);
    let [nr, args @ ..] = why.words;
    (nr, args)
}
