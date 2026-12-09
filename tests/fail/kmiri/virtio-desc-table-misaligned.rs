//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-blk.toml -Zmiri-permissive-provenance
//@error-in-other-file: breaks alignment constraints

//! The descriptor table address is 8-byte aligned, not 16 (VIRTIO 1.3, 2.7.10.1).

#[path = "../../../dev/test_utils/virtio_blk.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        prepare_paging();
        kern_miri_alloc_pages(RINGS, 1);
        kern_miri_zero(RINGS, 1);
        reg_write(0x070, 0);
        reg_write(0x070, 1);
        reg_write(0x070, 1 | 2);
        reg_write(0x014, 1);
        reg_write(0x024, 1);
        reg_write(0x020, 1);
        reg_write(0x070, 1 | 2 | 8);
        reg_write(0x030, 0);
        reg_write(0x038, QUEUE_SIZE as u32);
        reg_write(0x080, (DESC + 8) as u32);
        reg_write(0x084, 0);
        reg_write(0x090, AVAIL as u32);
        reg_write(0x094, 0);
        reg_write(0x0a0, USED as u32);
        reg_write(0x0a4, 0);
        reg_write(0x044, 1);
        reg_write(0x070, 1 | 2 | 8 | 4);
        notify();
    }
}
