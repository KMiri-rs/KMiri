//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-rng-translated.toml -Zmiri-permissive-provenance

//! A device address stands for one piece of memory at a time.

#[path = "../../../dev/test_utils/virtio_rng.rs"]
mod utils;

use utils::*;

static mut BUFS: [u8; 32] = [0; 32];

fn main() {
    unsafe {
        prepare_paging();
        let bufs = (&raw mut BUFS).cast::<u8>();
        kern_miri_dma_map(0x20_0000_0000, bufs, 16, 1);
        kern_miri_dma_map(0x20_0000_0008, bufs.add(16), 16, 1); //~ ERROR: other memory
    }
}
