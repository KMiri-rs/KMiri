//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-blk.toml -Zmiri-permissive-provenance

//! There are three directions.

#[path = "../../../dev/test_utils/virtio_blk_dma_map.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        prepare_paging();
        kern_miri_dma_map(DST, phys(DST), 0, BOTH + 1); //~ ERROR: direction 3
    }
}
