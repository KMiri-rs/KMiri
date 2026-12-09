//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-blk.toml -Zmiri-permissive-provenance
//@error-in-other-file: invalid available ring index

//! The driver claims 6 new available entries in a queue of 4.

#[path = "../../../dev/test_utils/virtio_blk.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        init_device();
        kern_miri_alloc_pages(DST, 1);
        submit(T_IN, 1, DST);
        phys::<u16>(AVAIL + 2).write_volatile(6);
        notify();
    }
}
