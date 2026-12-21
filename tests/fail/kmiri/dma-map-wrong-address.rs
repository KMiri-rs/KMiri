//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-blk.toml -Zmiri-permissive-provenance

//! On a machine that does not translate the addresses the devices use, the
//! device address of memory is its physical address.

#[path = "../../../dev/test_utils/virtio_blk_dma_map.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        prepare_paging();
        kern_miri_alloc_pages(DST, 1);
        kern_miri_dma_map(DST + 0x1000, phys(DST), 0x1000, BOTH); //~ ERROR: is not the physical address
    }
}
