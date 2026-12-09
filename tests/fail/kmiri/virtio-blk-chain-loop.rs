//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-blk.toml -Zmiri-permissive-provenance
//@error-in-other-file: not a block request

//! The status descriptor chains back to the header: a loop.

#[path = "../../../dev/test_utils/virtio_blk.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        init_device();
        kern_miri_alloc_pages(DST, 1);
        submit(T_IN, 1, DST);
        phys::<u16>(DESC + 32 + 12).write_volatile(2 | 1);
        phys::<u16>(DESC + 32 + 14).write_volatile(0);
        notify();
    }
}
