//! What a user program that is a Rust function is written with (see
//! `src/shims/kmiri_user_flow.rs`).

#![allow(dead_code)]

use std::marker::PhantomData;
use std::mem::{MaybeUninit, size_of};

unsafe extern "Rust" {
    fn kern_miri_u_call(nr: usize, args: *const usize, ret: *mut usize);
    fn kern_miri_u_child(func: fn(*const u8), data: *const u8, size: usize);
    fn kern_miri_u_addr(func: fn(*const u8), at: usize) -> usize;
    fn kern_miri_u_load(addr: usize, dst: *mut u8, len: usize, atomic: bool);
    fn kern_miri_u_store(addr: usize, src: *const u8, len: usize, atomic: bool);
    fn kern_miri_u_cas(addr: usize, old: *mut u8, new: *const u8, len: usize);
}

pub const EXIT: usize = 60;
pub const FORK: usize = 57;

/// Makes a system call; returns what the kernel left in the result register.
#[track_caller]
pub fn syscall(nr: usize, args: &[usize]) -> isize {
    let mut all = [0; 6];
    all[..args.len()].copy_from_slice(args);
    let mut ret = [0usize; 4];
    unsafe { kern_miri_u_call(nr, all.as_ptr(), ret.as_mut_ptr()) };
    ret[0] as isize
}

#[track_caller]
pub fn exit(code: usize) -> ! {
    syscall(EXIT, &[code]);
    panic!("the exit returned")
}

/// Forks. The child runs `child` and exits with its result. It has the
/// values that `child` captures as they are now; `Copy + 'static` keeps out
/// what it would share with the parent.
#[track_caller]
pub fn fork<F: FnOnce() -> usize + Copy + 'static>(child: F) -> isize {
    fn start<F: FnOnce() -> usize + Copy + 'static>(data: *const u8) {
        let child: F = unsafe { data.cast::<F>().read_unaligned() };
        exit(child())
    }
    unsafe { kern_miri_u_child(start::<F>, (&raw const child).cast(), size_of::<F>()) };
    syscall(FORK, &[])
}

/// The address in user mode of `func`: a program or a signal handler.
pub fn address_of(func: fn(*const u8)) -> usize {
    unsafe { kern_miri_u_addr(func, 0) }
}

/// Makes `at` the entry of the program `func`, as in its executable, or, from a
/// program, the address of its handler `func`.
pub fn place(func: fn(*const u8), at: usize) {
    unsafe { kern_miri_u_addr(func, at) };
}

/// The words the kernel starts a program or a handler with.
pub fn start_words(data: *const u8) -> [usize; 4] {
    unsafe { data.cast::<[usize; 4]>().read() }
}

/// A `T` in user memory.
pub struct UPtr<T>(pub usize, PhantomData<T>);

impl<T> Clone for UPtr<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for UPtr<T> {}

impl<T: Copy> UPtr<T> {
    pub fn new(addr: usize) -> Self {
        UPtr(addr, PhantomData)
    }

    /// The `n`-th `T` from here.
    pub fn at(self, n: usize) -> Self {
        Self::new(self.0 + n * size_of::<T>())
    }

    #[track_caller]
    fn get(self, atomic: bool) -> T {
        let mut value = MaybeUninit::<T>::uninit();
        unsafe {
            kern_miri_u_load(self.0, value.as_mut_ptr().cast(), size_of::<T>(), atomic);
            value.assume_init()
        }
    }

    #[track_caller]
    fn put(self, value: T, atomic: bool) {
        unsafe { kern_miri_u_store(self.0, (&raw const value).cast(), size_of::<T>(), atomic) }
    }

    #[track_caller]
    pub fn load(self) -> T {
        self.get(false)
    }

    #[track_caller]
    pub fn store(self, value: T) {
        self.put(value, false)
    }

    #[track_caller]
    pub fn atomic_load(self) -> T {
        self.get(true)
    }

    #[track_caller]
    pub fn atomic_store(self, value: T) {
        self.put(value, true)
    }

    /// Stores `new` if `old` is there; returns what was there.
    #[track_caller]
    pub fn compare_exchange(self, mut old: T, new: T) -> T {
        unsafe {
            kern_miri_u_cas(self.0, (&raw mut old).cast(), (&raw const new).cast(), size_of::<T>())
        };
        old
    }
}
