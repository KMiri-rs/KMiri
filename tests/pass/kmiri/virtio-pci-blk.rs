//@compile-flags: -Zkmiri-toml=dev/test_utils/pci.toml -Zmiri-permissive-provenance

//! The virtio block device that `[[virtio_blk_pci]]` adds (8 sectors), on the
//! modern virtio PCI transport: its device-specific configuration holds the
//! capacity, and it reads and writes sectors as the MMIO one does
//! (byte `i` of the disk is initially `i % 251`).

#[path = "../../../dev/test_utils/pci_util.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        let slot = SLOT_BLK as usize;
        let bar = init_device(slot);
        assert_eq!(bar, 0xfe00_4000, "the second 64-bit BAR");
        assert_eq!(bar_read(bar, DEVICE_CFG, 4), 8, "capacity, low half");
        assert_eq!(bar_read(bar, DEVICE_CFG, 8), 8, "capacity, as 8 bytes");

        let data = DST;
        kern_miri_alloc_pages(data, 1);
        zero_frames(data, 1);
        hand_over(data, 0x1000);
        assert_eq!(blk_request(bar, 0, 1, data), 0);
        assert_eq!(used_idx(), 1);
        for i in 0..512 {
            assert_eq!(phys::<u8>(data + i).read_volatile(), ((512 + i) % 251) as u8);
        }
        for i in 0..512 {
            phys::<u8>(data + i).write_volatile(0xa5);
        }
        assert_eq!(blk_request(bar, 1, 3, data), 0);
        zero_frames(data, 1);
        assert_eq!(blk_request(bar, 0, 3, data), 0);
        assert!((0..512).all(|i| phys::<u8>(data + i).read_volatile() == 0xa5));
        assert_eq!(blk_request(bar, 0, 8, data), 1, "beyond the disk");
        assert_eq!(used_idx(), 4);
    }
}
