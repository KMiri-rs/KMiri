//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-rng-async.toml -Zmiri-permissive-provenance
//@error-in-other-file: has not handed the byte

//! With a `delay`, the entropy device fills a buffer some time after the
//! driver notified it. A driver that takes the buffer back without waiting
//! for that lets the device write memory that is no longer handed to it.

#[path = "../../../dev/test_utils/virtio_rng.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        init_device();
        kern_miri_alloc_pages(DST, 1);
        zero_frames(DST, 1);
        hand_over(DST, 0x1000);
        let idx = used_idx();
        request(0, DST, 32);
        kern_miri_dma_unmap(DST, 0x1000);
        while used_idx() == idx {}
    }
}
