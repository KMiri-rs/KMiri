//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-blk.toml -Zmiri-permissive-provenance

//! Memory handed over for the device to write is not the device's to read.

#[path = "../../../dev/test_utils/virtio_blk_dma_map.rs"]
mod utils;

use utils::*;

static mut BUF: [u8; 512] = [0; 512];

fn main() {
    unsafe {
        init_mapped_device();
        let buf = (&raw mut BUF).cast::<u8>();
        kern_miri_dma_map(buf.addr() - KERNEL, buf, 512, FROM_DEVICE);
        submit(T_OUT, 1, buf.addr() - KERNEL);
        // The store that notifies the device of queue 0.
        at(LINEAR + DEVICE + 0x050).cast::<u32>().write_volatile(0); //~ ERROR: has not handed
    }
}
