//@compile-flags: -Zkmiri-toml=dev/test_utils/pci.toml -Zmiri-permissive-provenance

//! A driver that accepts `VIRTIO_RING_F_EVENT_IDX` (VIRTIO 1.3, 2.7.10), here
//! of the entropy device on virtio-pci:
//!
//! - After taking a buffer the device writes the available event, at the end
//!   of the used ring: the index of the next buffer it will take, as QEMU's
//!   `virtqueue_split_pop` does.
//! - After using buffers it interrupts only if the used index passed the used
//!   event that the driver wrote at the end of the available ring; the flags
//!   of the available ring no longer count.

#[path = "../../../dev/test_utils/pci_util.rs"]
mod utils;

use utils::*;

/// `used_event`: after the 4 entries of the available ring.
const USED_EVENT: usize = AVAIL + 4 + 2 * QUEUE_SIZE;
/// `avail_event`: after the 4 entries of the used ring.
const AVAIL_EVENT: usize = USED + 4 + 8 * QUEUE_SIZE;
const F_EVENT_IDX: u64 = 1 << 29;

fn main() {
    unsafe {
        let bar = init_device_accepting(SLOT_RNG as usize, 1 << 32 | F_EVENT_IDX);
        let data = DST;
        kern_miri_alloc_pages(data, 1);
        hand_over(data, 0x1000);
        assert_eq!(phys::<u16>(AVAIL_EVENT).read_volatile(), 0);

        // The driver wants to hear of the first buffer used (index 0).
        phys::<u16>(USED_EVENT).write_volatile(0);
        rng_request(bar, data, 16);
        assert_eq!(used_idx(), 1);
        assert_eq!(phys::<u16>(AVAIL_EVENT).read_volatile(), 1, "notify me of buffer 1");
        assert_eq!(bar_read(bar, ISR, 1), 1, "used index passed the used event");

        // Not of the second: the used event is further on. The flag that asks
        // for no interrupt is clear, but with the event index it does not count.
        phys::<u16>(USED_EVENT).write_volatile(5);
        rng_request(bar, data, 16);
        assert_eq!(used_idx(), 2);
        assert_eq!(phys::<u16>(AVAIL_EVENT).read_volatile(), 2);
        assert_eq!(bar_read(bar, ISR, 1), 0, "no interrupt before the used event");

        // Of the third (index 2), and with the flag set: it does not count either.
        phys::<u16>(USED_EVENT).write_volatile(2);
        phys::<u16>(AVAIL).write_volatile(1);
        rng_request(bar, data, 16);
        assert_eq!(used_idx(), 3);
        assert_eq!(phys::<u16>(AVAIL_EVENT).read_volatile(), 3);
        assert_eq!(bar_read(bar, ISR, 1), 1);
    }
}
