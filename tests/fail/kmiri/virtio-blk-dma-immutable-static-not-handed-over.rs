//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-blk.toml -Zmiri-permissive-provenance

//! As `virtio-blk-dma-immutable-static.rs`, but the driver gave the device the
//! address without handing the memory over. The write to an immutable static
//! is what is reported, with a note on the other mistake.

#[path = "../../../dev/test_utils/virtio_blk.rs"]
mod utils;

use utils::*;

static VICTIM: [u8; 512] = [0; 512];

fn main() {
    unsafe {
        init_device();
        submit(T_IN, 1, (&raw const VICTIM).addr() - KERNEL);
        at(LINEAR + DEVICE + 0x050).cast::<u32>().write_volatile(0); //~ ERROR: read-only
    }
}
