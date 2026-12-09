//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-blk.toml -Zmiri-permissive-provenance
//@error-in-other-file: descriptor chain too short

//! The data descriptor's next index (9) is outside a queue of 4.

#[path = "../../../dev/test_utils/virtio_blk.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        init_device();
        kern_miri_alloc_pages(DST, 1);
        submit(T_IN, 1, DST);
        phys::<u16>(DESC + 16 + 14).write_volatile(9);
        notify();
    }
}
