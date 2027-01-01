//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-blk.toml -Zmiri-permissive-provenance

//! Memory that the kernel took back from the devices can be freed: pages,
//! memory of a pool, and objects. So can an object in a pool that is handed
//! over as a whole for as long as it lives, as a pool of DMA buffers is.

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
        assert_eq!(request(T_IN, 1, DST + 0x200), 0);
        kern_miri_dma_unmap(DST + 0x200, 512);
        assert_eq!(buf.add(1).read(), disk_byte(513));
        kern_miri_object_died(buf, 512, 512);

        kern_miri_dma_map(DST, block(0), POOL_SIZE, BOTH);
        for sector in 1..3 {
            let buf = kern_miri_object_born(block(0x200), 512, 512);
            assert_eq!(request(T_IN, sector, DST + 0x200), 0);
            assert_eq!(buf.add(1).read_volatile(), disk_byte(512 * sector as usize + 1));
            kern_miri_object_died(buf, 512, 512);
        }
        kern_miri_dma_unmap(DST, POOL_SIZE);

        // Only what is next to the freed page is still handed over.
        hand_over(DST + 0x1000, 0x1000);
        kern_miri_pool_died(block(0), 0x1000);
        kern_miri_dealloc_pages(DST, 1);
    }
}
