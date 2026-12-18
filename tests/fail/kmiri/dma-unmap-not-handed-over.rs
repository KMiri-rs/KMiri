//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-blk.toml -Zmiri-permissive-provenance

//! Taking back what was not handed over, here a second time, is reported.

#[path = "../../../dev/test_utils/virtio_blk_dma_map.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        init_mapped_device();
        kern_miri_dma_unmap(phys(RINGS), 0x1000);
        kern_miri_dma_unmap(phys(RINGS), 0x1000); //~ ERROR: are not handed to devices
    }
}
