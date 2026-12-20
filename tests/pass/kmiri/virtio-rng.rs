//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-rng.toml -Zmiri-permissive-provenance

//! The virtio entropy device that `[[virtio_rng]]` in the KMiri config adds,
//! as QEMU 11.1's `virtio-rng-device`:
//!
//! - It offers what QEMU's offers: indirect descriptors, the event index,
//!   version 1 and queue reset; one queue of at most 8 entries; no
//!   configuration space.
//! - A buffer made available is filled when the driver notifies the queue,
//!   and the used-buffer interrupt reaches the CPU through the PLIC.
//! - With `VIRTQ_AVAIL_F_NO_INTERRUPT` set, it fills the buffer without
//!   interrupting.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/virtio_rng.rs"]
mod utils;

use std::sync::atomic::{AtomicUsize, Ordering};

use utils::*;

const EXTERNAL: u8 = 11;
static ENTRIES: AtomicUsize = AtomicUsize::new(0);

extern "Rust" fn handler(vector: u8) {
    assert_eq!(vector, EXTERNAL);
    unsafe {
        assert_eq!(plic_read(0x20_0004), SOURCE as u32);
        assert_eq!(reg_read(0x060), 1, "used buffer notification");
        reg_write(0x064, 1);
        plic_write(0x20_0004, SOURCE as u32);
    }
    ENTRIES.fetch_add(1, Ordering::SeqCst);
}

fn main() {
    unsafe {
        init_device();
        assert_eq!(reg_read(0x070), 15);
        reg_write(0x014, 0);
        assert_eq!(reg_read(0x010), 0x3000_0000);
        reg_write(0x014, 1);
        assert_eq!(reg_read(0x010), 0x101);
        reg_write(0x014, 2);
        assert_eq!(reg_read(0x010), 0x101, "any selector but 0 is 1");
        reg_write(0x030, 1);
        assert_eq!(reg_read(0x034), 0);
        reg_write(0x030, 0);
        assert_eq!(reg_read(0x034), 1024);
        assert_eq!(at(LINEAR + DEVICE + 0x100).cast::<u32>().read_volatile(), 0xffff_ffff);
        irq::register_entry(handler);
        plic_write(4 * SOURCE, 1);
        plic_write(0x2000, 1 << SOURCE);
        irq::enable();

        let data = DST;
        kern_miri_alloc_pages(data, 1);
        zero_frames(data, 1);
        hand_over(data, 0x1000);
        request(0, data, 32);
        while ENTRIES.load(Ordering::SeqCst) < 1 {
            std::hint::black_box(());
        }
        assert_eq!(used_idx(), 1);
        assert_eq!(used(0), (0, 32));
        let first: Vec<u8> = (0..32).map(|i| phys::<u8>(data + i).read_volatile()).collect();
        assert!(first.iter().any(|&b| b != 0), "random bytes");

        // No interrupt this time.
        phys::<u16>(AVAIL).write_volatile(1);
        zero_frames(data, 1);
        request(1, data, 16);
        assert_eq!(used_idx(), 2);
        assert_eq!(used(1), (1, 16));
        assert_eq!(reg_read(0x060), 0);
        assert!((0..16).any(|i| phys::<u8>(data + i).read_volatile() != 0));
        assert!((16..64).all(|i| phys::<u8>(data + i).read_volatile() == 0));
        irq::disable();
        assert_eq!(ENTRIES.load(Ordering::SeqCst), 1);
    }
}
