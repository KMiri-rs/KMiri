//@revisions: inside after
//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! Frames become a mapped block, and stop being one, with the bytes that they
//! hold (see `vmap`). An atomic word there is still the one that a thread
//! stored: whoever loads it, in the block (`inside`) or in the frame once the block
//! ended (`after`), synchronizes with that thread. The thread that maps the frames has
//! no part in this.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/vmap.rs"]
mod vmap;

use std::hint::spin_loop;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread;

use vmap::*;

static mut DATA: u32 = 0;
/// Set when the word is stored. Orders nothing.
static STORED: AtomicBool = AtomicBool::new(false);

fn wait_stored() {
    while !STORED.load(Ordering::Relaxed) {
        spin_loop();
    }
}

fn store(word: &AtomicU32) {
    unsafe { DATA = 7 };
    word.store(1, Ordering::Release);
}

fn main() {
    unsafe {
        frames();
        let in_frame = &*linear(1, 0).cast::<AtomicU32>();
        in_frame.store(0, Ordering::Relaxed);
        if cfg!(inside) {
            let writer = thread::spawn(|| {
                store(in_frame);
                STORED.store(true, Ordering::Relaxed);
            });
            wait_stored();
            let in_block = &*block(0x2000).add(0x1000).cast::<AtomicU32>();
            let old = in_block.compare_exchange(1, 2, Ordering::AcqRel, Ordering::Acquire);
            assert_eq!(old, Ok(1));
            assert_eq!({ DATA }, 7);
            writer.join().unwrap();
        } else {
            let reader = thread::spawn(|| {
                wait_stored();
                assert_eq!(in_frame.load(Ordering::Acquire), 1);
                assert_eq!({ DATA }, 7);
            });
            // The store in the frame that is older than the one in the block.
            in_frame.store(0, Ordering::Relaxed);
            let object = block(0x2000);
            let in_block = &*object.add(0x1000).cast::<AtomicU32>();
            thread::spawn(|| store(in_block)).join().unwrap();
            kern_miri_pool_died(object, 0x2000);
            STORED.store(true, Ordering::Relaxed);
            reader.join().unwrap();
        }
    }
}
