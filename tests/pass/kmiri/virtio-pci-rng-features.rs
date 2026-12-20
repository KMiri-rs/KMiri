//@compile-flags: -Zkmiri-toml=dev/test_utils/pci.toml -Zmiri-permissive-provenance

//! A driver may accept the indirect descriptors and queue reset that the
//! virtio entropy device offers, as Asterinas' driver does, as long as it does
//! not use them: the device then works as without them.

#[path = "../../../dev/test_utils/pci_util.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        let bar = init_device_accepting(SLOT_RNG as usize, 1 << 32 | 1 << 28 | 1 << 40);
        assert_eq!(bar_read(bar, 0x14, 1), 15, "FEATURES_OK stays set");
        let data = DST;
        kern_miri_alloc_pages(data, 1);
        zero_frames(data, 1);
        hand_over(data, 0x1000);
        rng_request(bar, data, 16);
        assert_eq!(used(0), (0, 16));
        assert!((0..16).any(|i| phys::<u8>(data + i).read_volatile() != 0));
    }
}
