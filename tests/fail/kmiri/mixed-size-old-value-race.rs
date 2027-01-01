//@revisions: lower upper
//@compile-flags: -Zmiri-permissive-provenance

//! No user program is part of this: a store of 2 bytes after one of 4 bytes at the same
//! place, in the `lower` half or in both. A load that still gets the older value
//! acquires nothing from it.

use std::hint::spin_loop;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, Ordering};
use std::thread;

static mut DATA: u32 = 0;

fn main() {
    for _ in 0..50 {
        let wide = AtomicU32::new(0);
        let halves = unsafe { &*wide.as_ptr().cast::<[AtomicU16; 2]>() };
        // `stored` orders the two stores, `told` orders nothing.
        let (stored, told) = (AtomicBool::new(false), AtomicBool::new(false));
        thread::scope(|scope| {
            scope.spawn(|| {
                while !told.load(Ordering::Relaxed) {
                    spin_loop();
                }
                if halves[if cfg!(upper) { 1 } else { 0 }].load(Ordering::Acquire) == 1 {
                    assert_eq!(unsafe { (&raw const DATA).read() }, 1); //~ ERROR: Data race detected
                }
            });
            scope.spawn(|| {
                unsafe { DATA = 1 };
                wide.store(0x0001_0001, Ordering::Release);
                stored.store(true, Ordering::Release);
            });
            scope.spawn(|| {
                while !stored.load(Ordering::Acquire) {
                    spin_loop();
                }
                halves[0].store(5, Ordering::Relaxed);
                if cfg!(upper) {
                    halves[1].store(5, Ordering::Relaxed);
                }
                told.store(true, Ordering::Relaxed);
            });
        });
    }
}
