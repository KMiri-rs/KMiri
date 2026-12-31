//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! A copy of the kernel that may fault reads as a relaxed load does: with an acquire
//! fence after it, the kernel synchronizes with the store whose value it copied. The
//! word is in an object of the kernel, or on an untyped page.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use std::hint::spin_loop;
use std::sync::atomic::{AtomicU32, Ordering, fence};
use std::thread;

use utils::*;

unsafe extern "Rust" {
    fn kern_miri_atomic_cmpxchg_u32(
        ptr: *mut u32,
        old_val: u32,
        new_val: u32,
        fault: *mut [usize; 2],
    ) -> u32;
}

static mut DATA: [u32; 2] = [0; 2];
static WORD: AtomicU32 = AtomicU32::new(0);

fn wait(word: *const u8) {
    let mut value = 0u32;
    let mut fault = [0usize; 2];
    while value == 0 {
        spin_loop();
        assert_eq!(unsafe { kern_miri_copy((&raw mut value).cast(), word, 4, &mut fault) }, 4);
    }
    fence(Ordering::Acquire);
}

fn main() {
    unsafe {
        prepare_paging();
        kern_miri_alloc_pages(DST, 1);
        zero_frames(DST, 1);
        let writer = thread::spawn(|| {
            DATA[0] = 7;
            WORD.store(1, Ordering::Release);
            DATA[1] = 8;
            let word = at(LINEAR + DST).cast::<u32>();
            assert_eq!(kern_miri_atomic_cmpxchg_u32(word, 0, 1, std::ptr::null_mut()), 0);
        });
        wait(WORD.as_ptr().cast());
        assert_eq!({ DATA[0] }, 7);
        wait(at(LINEAR + DST));
        assert_eq!({ DATA[1] }, 8);
        writer.join().unwrap();
    }
}
