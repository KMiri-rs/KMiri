//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-blk.toml -Zmiri-permissive-provenance

//! The kernel frees an object that it handed to a device and did not take
//! back, before the device is done with it.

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
        let buf = kern_miri_object_born(block(0x200), 512, 512);
        kern_miri_dma_map(DST + 0x200, buf, 512, FROM_DEVICE);
        kern_miri_object_died(buf, 512, 512); //~ ERROR: is still handed to devices
    }
}
