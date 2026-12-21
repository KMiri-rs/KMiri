//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-rng-translated.toml -Zmiri-permissive-provenance
//@error-in-other-file: read-only

//! What address translation lets through is an access like any other: the
//! kernel handed an immutable static to the device to write into.

#[path = "../../../dev/test_utils/virtio_rng.rs"]
mod utils;

use utils::*;

static VICTIM: [u8; 16] = [0; 16];

fn main() {
    unsafe {
        init_device_with(1 << 32 | 1 << 33, 0x10_0000_0000);
        let daddr = 0x20_0000_0000;
        kern_miri_dma_map(daddr, (&raw const VICTIM).cast_mut().cast(), 16, 1);
        // Notifies the device.
        request(0, daddr, 16);
    }
}
