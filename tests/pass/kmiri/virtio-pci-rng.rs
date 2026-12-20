//@compile-flags: -Zkmiri-toml=dev/test_utils/pci.toml -Zmiri-permissive-provenance

//! The virtio entropy device that `[[virtio_rng_pci]]` adds, on the modern
//! virtio PCI transport of QEMU's `virtio-rng-pci,disable-legacy=on`:
//!
//! - The driver finds the regions through the capabilities: all in BAR 4, the
//!   common configuration at 0, the ISR at 0x1000, the device-specific
//!   configuration at 0x2000, the notification area at 0x3000 with a
//!   multiplier of 4.
//! - The common configuration registers read as QEMU's `virtio_pci_common_read`:
//!   by offset, whatever the size of the access; one queue (`num_queues`),
//!   whose size starts at its maximum of 8; version 1 among the features.
//! - A queue's addresses and size take effect when `queue_enable` gets 1.
//! - A buffer made available is filled when the driver notifies the queue.
//!   Reading the ISR returns the queue interrupt bit and clears it.
//! - Writing 0 to the status resets the device.

#[path = "../../../dev/test_utils/pci_util.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        // The driver walks the capabilities through the memory-mapped window,
        // which needs the paging that `init_device` sets up.
        paging();
        let slot = SLOT_RNG as usize;
        let expected = [(1, COMMON, 0x1000), (3, ISR, 0x1000), (4, DEVICE_CFG, 0x1000), (2, NOTIFY, 0x1000)];
        for (cfg_type, offset, length) in expected {
            let cap = find_cap(slot, cfg_type);
            assert_eq!(ecam_read(slot, cap + 2, 1), if cfg_type == 2 { 20 } else { 16 }, "cap_len");
            assert_eq!(ecam_read(slot, cap + 4, 1), 4, "BAR 4");
            assert_eq!(ecam_read(slot, cap + 8, 4), offset as u32);
            assert_eq!(ecam_read(slot, cap + 12, 4), length);
        }
        assert_eq!(ecam_read(slot, find_cap(slot, 2) + 16, 4), 4, "notify_off_multiplier");

        let bar = init_device(slot);
        assert_eq!(bar, 0xfe00_0000);
        // Features, by offset, whatever the size.
        bar_write(bar, 0x00, 4, 0);
        assert_eq!(bar_read(bar, 0x04, 4), 0x3000_0000, "indirect descriptors, event index");
        bar_write(bar, 0x00, 4, 1);
        assert_eq!(bar_read(bar, 0x04, 4), 0x101, "version 1, queue reset");
        assert_eq!(bar_read(bar, 0x04, 1), 0x01);
        assert_eq!(bar_read(bar, 0x12, 2), 1, "num_queues");
        assert_eq!(bar_read(bar, 0x14, 1), 15);
        assert_eq!(bar_read(bar, 0x1c, 2), 1, "queue_enable");
        assert_eq!(bar_read(bar, 0x18, 2), QUEUE_SIZE as u64);
        assert_eq!(bar_read(bar, 0x20, 4), DESC as u64);
        bar_write(bar, 0x16, 2, 1);
        assert_eq!(bar_read(bar, 0x18, 2), 0, "no queue 1");
        assert_eq!(bar_read(bar, 0x1c, 2), 0);
        bar_write(bar, 0x16, 2, 0);
        assert_eq!(bar_read(bar, 0x58, 4), 0, "no such register");

        let data = DST;
        kern_miri_alloc_pages(data, 1);
        zero_frames(data, 1);
        hand_over(data, 0x1000);
        assert_eq!(bar_read(bar, ISR, 1), 0);
        rng_request(bar, data, 32);
        assert_eq!(used_idx(), 1);
        assert_eq!(used(0), (0, 32));
        assert!((0..32).any(|i| phys::<u8>(data + i).read_volatile() != 0), "random bytes");
        assert!((32..64).all(|i| phys::<u8>(data + i).read_volatile() == 0));
        assert_eq!(bar_read(bar, ISR, 1), 1, "queue interrupt");
        assert_eq!(bar_read(bar, ISR, 1), 0, "read clears it");

        bar_write(bar, 0x14, 1, 0);
        assert_eq!(bar_read(bar, 0x14, 1), 0);
        assert_eq!(bar_read(bar, 0x1c, 2), 0, "the queue is disabled");
        assert_eq!(bar_read(bar, 0x18, 2), 8, "size back to the maximum");
    }
}
