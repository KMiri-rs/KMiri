//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-rng.toml -Zmiri-permissive-provenance

//! The driver accepts VIRTIO_F_INDIRECT_DESC and hands virtio-rng an
//! indirect table of two writable buffers: the device fills both.

#[path = "../../../dev/test_utils/virtio_rng.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        prepare_paging();
        kern_miri_alloc_pages(RINGS, 1);
        zero_frames(RINGS, 1);
        hand_over(RINGS, 0x1000);
        reg_write(0x070, 0);
        reg_write(0x070, 1);
        reg_write(0x070, 1 | 2);
        reg_write(0x024, 1);
        reg_write(0x020, 1);
        reg_write(0x024, 0);
        reg_write(0x020, 1 << 28);
        reg_write(0x070, 1 | 2 | 8);
        assert_eq!(reg_read(0x070), 1 | 2 | 8, "FEATURES_OK");
        reg_write(0x030, 0);
        reg_write(0x038, QUEUE_SIZE as u32);
        reg_write(0x080, DESC as u32);
        reg_write(0x090, AVAIL as u32);
        reg_write(0x0a0, USED as u32);
        reg_write(0x044, 1);
        reg_write(0x070, 1 | 2 | 8 | 4);
        kern_miri_alloc_pages(DST, 1);
        hand_over(DST, 0x1000);
        let table = RINGS + 0x400;
        for (i, off) in [(0usize, 0usize), (1, 0x100)] {
            let d = table + 16 * i;
            phys::<u64>(d).write_volatile((DST + off) as u64);
            phys::<u32>(d + 8).write_volatile(16);
            phys::<u16>(d + 12).write_volatile(if i == 0 { 2 | 1 } else { 2 });
            phys::<u16>(d + 14).write_volatile(1);
        }
        phys::<u64>(DESC).write_volatile(table as u64);
        phys::<u32>(DESC + 8).write_volatile(32);
        phys::<u16>(DESC + 12).write_volatile(4);
        phys::<u16>(AVAIL + 4).write_volatile(0);
        phys::<u16>(AVAIL + 2).write_volatile(1);
        reg_write(0x050, 0);
        assert_eq!(used_idx(), 1);
        let (head, len) = used(0);
        assert_eq!((head, len), (0, 32));
    }
}
