//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-rng.toml -Zmiri-permissive-provenance

//! A driver may accept the indirect descriptors and queue reset that the
//! virtio entropy device offers, as Asterinas' driver does, as long as it does
//! not use them: the device then works as without them.

#[path = "../../../dev/test_utils/virtio_rng.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        init_device_accepting(1 << 32 | 1 << 28 | 1 << 40);
        assert_eq!(reg_read(0x070), 15, "FEATURES_OK stays set");
        let data = DST;
        kern_miri_alloc_pages(data, 1);
        zero_frames(data, 1);
        hand_over(data, 0x1000);
        request(0, data, 16);
        assert_eq!(used(0), (0, 16));
        assert!((0..16).any(|i| phys::<u8>(data + i).read_volatile() != 0));
    }
}
