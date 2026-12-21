//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-rng-translated.toml -Zmiri-permissive-provenance
//@error-in-other-file: a device tried to write 16 bytes at device address

//! On a machine that translates the addresses the devices use, a device's
//! access against the direction is blocked. The buffer was handed over twice,
//! to be read and then to be written, and taking it back once undoes the
//! second.

#[path = "../../../dev/test_utils/virtio_rng.rs"]
mod utils;

use utils::*;

static mut BUF: [u8; 16] = [0; 16];

fn main() {
    unsafe {
        init_device_with(1 << 32 | 1 << 33, 0x10_0000_0000);
        let buf = (&raw mut BUF).cast::<u8>();
        let daddr = 0x20_0000_0000;
        kern_miri_dma_map(daddr, buf, 16, 0);
        kern_miri_dma_map(daddr, buf, 16, 1);
        kern_miri_dma_unmap(daddr, 16);
        // Notifies the device.
        request(0, daddr, 16);
    }
}
