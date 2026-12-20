//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-blk.toml -Zmiri-permissive-provenance

//! A kernel that hands memory to devices handed the rings over, but not the
//! data buffer of a read request: the device's write to it is reported.

#[path = "../../../dev/test_utils/virtio_blk_dma_map.rs"]
mod utils;

use utils::*;

static mut BUF: [u8; 512] = [0; 512];

fn main() {
    unsafe {
        init_mapped_device();
        let buf = (&raw mut BUF).cast::<u8>();
        submit(T_IN, 1, buf.addr() - KERNEL);
        // The store that notifies the device of queue 0.
        at(LINEAR + DEVICE + 0x050).cast::<u32>().write_volatile(0); //~ ERROR: has not handed
    }
}
