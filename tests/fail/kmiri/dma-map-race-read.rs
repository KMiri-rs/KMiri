//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-blk.toml -Zmiri-permissive-provenance

//! The device wrote the buffer that the kernel handed to it, and the kernel
//! reads the buffer without having synchronized with the device: it did not
//! take the buffer back, loaded from no register of the device, took no
//! interrupt, and the read is not volatile. (The used ring that the fixture
//! reads is on untyped pages.)

#[path = "../../../dev/test_utils/virtio_blk_dma_map.rs"]
mod utils;

use utils::*;

static mut BUF: [u8; 512] = [0; 512];

fn main() {
    unsafe {
        init_mapped_device();
        let buf = (&raw mut BUF).cast::<u8>();
        kern_miri_dma_map(buf.addr() - KERNEL, buf, 512, FROM_DEVICE);
        assert_eq!(request(T_IN, 1, buf.addr() - KERNEL), 0);
        let _ = buf.read(); //~ ERROR: Data race detected
    }
}
