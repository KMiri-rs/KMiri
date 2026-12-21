//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-blk-image.toml -Zmiri-permissive-provenance

//! A virtio block device whose disk starts as a disk image (`file`, QEMU's
//! `-drive file=...,format=raw`): without `capacity_sectors` the disk is as
//! large as the image, its last sector padded with zeros. A driver reads the
//! image's bytes; what it writes stays in the disk in memory.

#[path = "../../../dev/test_utils/virtio_blk.rs"]
mod utils;

use utils::*;

fn main() {
    let image = include_bytes!("../../../dev/test_utils/kalloc-file.bin");
    unsafe {
        init_device();
        assert_eq!(reg_read(0x100), 1, "the image fills one sector");

        let data = DST;
        kern_miri_alloc_pages(data, 1);
        zero_frames(data, 1);
        hand_over(data, 0x1000);
        assert_eq!(request(T_IN, 0, data), 0);
        for i in 0..512 {
            let expected = image.get(i).copied().unwrap_or(0);
            assert_eq!(phys::<u8>(data + i).read_volatile(), expected);
        }
        for i in 0..512 {
            phys::<u8>(data + i).write_volatile(0xa5);
        }
        assert_eq!(request(T_OUT, 0, data), 0);
        zero_frames(data, 1);
        assert_eq!(request(T_IN, 0, data), 0);
        assert!((0..512).all(|i| phys::<u8>(data + i).read_volatile() == 0xa5));
        assert_eq!(request(T_IN, 1, data), 1, "beyond the disk");
    }
}
