//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-blk.toml -Zmiri-permissive-provenance

//! The device read the buffer that the kernel handed to it, and the kernel
//! writes the buffer without having synchronized with the device.

#[path = "../../../dev/test_utils/virtio_blk_dma_map.rs"]
mod utils;

use utils::*;

static mut BUF: [u8; 512] = [0; 512];

fn main() {
    unsafe {
        init_mapped_device();
        let buf = (&raw mut BUF).cast::<u8>();
        kern_miri_dma_map(buf.addr() - KERNEL, buf, 512, TO_DEVICE);
        assert_eq!(request(T_OUT, 1, buf.addr() - KERNEL), 0);
        buf.write(1); //~ ERROR: Data race detected
    }
}
