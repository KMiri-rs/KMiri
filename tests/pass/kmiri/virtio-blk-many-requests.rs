//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-blk.toml -Zmiri-permissive-provenance

//! A driver may make any number of requests: what the interpreter allocates
//! for itself while a device moves data (DMA) is given back when it is freed,
//! so the memory that the memory map reserves for the interpreter does not
//! run out.

#[path = "../../../dev/test_utils/virtio_blk.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        init_device();
        let data = DST;
        kern_miri_alloc_pages(data, 1);
        zero_frames(data, 1);
        hand_over(data, 0x1000);
        for i in 0..3000u64 {
            assert_eq!(request(T_IN, i % 8, data), 0);
        }
        assert_eq!(phys::<u8>(data).read_volatile(), ((7 * 512) % 251) as u8);
    }
}
