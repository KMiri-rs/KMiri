//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-blk.toml -Zmiri-permissive-provenance

//! The kernel frees a page that it handed to a device and did not take back.
//! The device could still write it when it belongs to someone else.

#[path = "../../../dev/test_utils/virtio_blk_dma_map.rs"]
mod utils;
#[path = "../../../dev/test_utils/pool_born.rs"]
mod pool_born;

use pool_born::kern_miri_dealloc_pages;
use utils::*;

fn main() {
    unsafe {
        init_mapped_device();
        kern_miri_alloc_pages(DST, 2);
        hand_over(DST + 0x1000, 512);
        kern_miri_dealloc_pages(DST, 2); //~ ERROR: is still handed to devices
    }
}
