//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-blk.toml -Zmiri-permissive-provenance

//! The kernel gives the memory of a pool back to the page allocator while a
//! buffer in it is still handed to a device.

#[path = "../../../dev/test_utils/virtio_blk_dma_map.rs"]
mod utils;
#[path = "../../../dev/test_utils/pool_born.rs"]
mod pool_born;

use pool_born::*;
use utils::*;

fn main() {
    unsafe {
        init_mapped_device();
        kern_miri_alloc_pages(DST, 2);
        kern_miri_pool_born(block(0), POOL_SIZE, 0x1000);
        hand_over(DST + 0x200, 512);
        kern_miri_pool_died(block(0), POOL_SIZE); //~ ERROR: is still handed to devices
    }
}
