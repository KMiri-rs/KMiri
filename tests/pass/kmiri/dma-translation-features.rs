//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-rng-translated.toml -Zmiri-permissive-provenance

//! A virtio device whose accesses are translated offers
//! `VIRTIO_F_ACCESS_PLATFORM` (bit 33), and does not take a driver that does
//! not accept it: `FEATURES_OK` stays clear, as on QEMU.

#[path = "../../../dev/test_utils/virtio_rng.rs"]
mod utils;

use utils::*;

/// The status after a driver that accepts the features `1 << 32` and up in
/// `high` sets `FEATURES_OK`.
unsafe fn status_accepting(high: u32) -> u32 {
    unsafe {
        reg_write(0x070, 0);
        reg_write(0x070, 1 | 2);
        reg_write(0x024, 1);
        reg_write(0x020, high);
        reg_write(0x070, 1 | 2 | 8);
        reg_read(0x070)
    }
}

fn main() {
    unsafe {
        prepare_paging();
        reg_write(0x014, 1);
        assert_eq!(reg_read(0x010) & 3, 3, "VERSION_1 and ACCESS_PLATFORM offered");
        assert_eq!(status_accepting(1), 1 | 2);
        assert_eq!(status_accepting(1 | 2), 1 | 2 | 8);
    }
}
