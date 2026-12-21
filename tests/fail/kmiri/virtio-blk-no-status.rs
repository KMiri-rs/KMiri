//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-blk.toml -Zmiri-permissive-provenance
//@error-in-other-file: the chain at 0 is not a block request

//! A chain without a byte the device may write has no place for the status of
//! the request: the device reports it.

#[path = "../../../dev/test_utils/virtio_blk.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        init_device();
        kern_miri_alloc_pages(DST, 1);
        hand_over(DST, 0x1000);
        submit(T_OUT, 0, DST);
        // The descriptor of the data ends the chain.
        phys::<u16>(DESC + 16 + 12).write_volatile(0);
        notify();
    }
}
