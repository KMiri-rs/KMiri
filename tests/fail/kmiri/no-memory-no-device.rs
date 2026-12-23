//@revisions: store atomic
//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! A volatile store and an atomic load at the address of a page frame that the
//! kernel does not have break a rule of the machine, as a volatile load does
//! (`mmio-no-device.rs`).

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

extern "Rust" {
    fn kern_miri_atomic_load_u32(ptr: *const u32, fault: *mut [usize; 2]) -> u32;
}

fn main() {
    unsafe {
        prepare_paging();
        let word = at(LINEAR + SRC).cast::<u32>();
        if cfg!(store) {
            word.write_volatile(1); //~[store] ERROR: a volatile write of 4 bytes
        } else {
            kern_miri_atomic_load_u32(word, std::ptr::null_mut()); //~[atomic] ERROR: an atomic access of 4 bytes
        }
    }
}
