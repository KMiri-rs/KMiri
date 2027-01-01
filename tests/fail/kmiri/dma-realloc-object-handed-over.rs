//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-blk.toml -Zmiri-permissive-provenance

//! The kernel reallocates an object that is still handed to a device, and the
//! object moves: the device keeps the old block.

#[path = "../../../dev/test_utils/virtio_blk_dma_map.rs"]
mod utils;
#[path = "../../../dev/test_utils/pool_born.rs"]
mod pool_born;

use pool_born::*;
use utils::*;

unsafe extern "Rust" {
    fn kern_miri_object_realloc_begin(ptr: *mut u8) -> *mut u8;
    fn kern_miri_object_realloc_end(
        old: *mut u8,
        new: *mut u8,
        size: usize,
        align: usize,
    ) -> *mut u8;
}

fn main() {
    unsafe {
        init_mapped_device();
        kern_miri_alloc_pages(DST, 2);
        kern_miri_pool_born(block(0), POOL_SIZE, 0x1000);
        let buf = kern_miri_object_born(block(0x200), 512, 512);
        kern_miri_dma_map(DST + 0x200, buf, 512, FROM_DEVICE);
        kern_miri_object_realloc_begin(buf);
        kern_miri_object_realloc_end(buf, block(0x1000), 1024, 512); //~ ERROR: is still handed to devices
    }
}
