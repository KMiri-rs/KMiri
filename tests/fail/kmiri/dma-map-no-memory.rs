//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-blk.toml -Zmiri-permissive-provenance

//! There has to be memory where the kernel says that it hands some over.

#[path = "../../../dev/test_utils/virtio_blk_dma_map.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        prepare_paging();
        kern_miri_dma_map(DST, at(0x4000_0000), 0x1000, BOTH); //~ ERROR: no physical memory
    }
}
