//@compile-flags: -Zkmiri-toml=dev/test_utils/pci-one-vector.toml -Zmiri-permissive-provenance

//! A virtio PCI device with one MSI-X vector (QEMU's `vectors=1`): the
//! message control register reports a table of one entry, and a driver that
//! writes vector 1 (the one it would give the queue on a device with two) as
//! `queue_msix_vector` reads back 0xffff, "no vector". The device then raises
//! no interrupt for the queue, even with MSI-X enabled and entry 0 unmasked;
//! the driver must poll the used ring or use another vector.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/pci_util.rs"]
mod utils;

use std::sync::atomic::{AtomicUsize, Ordering};

use utils::*;

static RUNS: AtomicUsize = AtomicUsize::new(0);

extern "Rust" fn entry(_vector: u8) {
    RUNS.fetch_add(1, Ordering::SeqCst);
}

fn main() {
    irq::register_entry(entry);
    unsafe {
        let slot = SLOT_RNG as usize;
        let bar = init_device(slot);
        assert_eq!(ecam_read(slot, 0x98 + 2, 2), 0, "a table of one entry");
        bar_write(bar, 0x1a, 2, 1);
        assert_eq!(bar_read(bar, 0x1a, 2), 0xffff);
        // Entry 0 is unmasked and MSI-X enabled, and still nothing arrives.
        let table = 0xfebd_0000;
        let write = |offset: usize, value: u32| {
            at(LINEAR + table + offset).cast::<u32>().write_volatile(value.into())
        };
        write(0, 0xfee0_0000);
        write(8, 0x41);
        write(12, 0);
        ecam_write(slot, 0x98 + 2, 2, 1 << 15);
        irq::enable();
        kern_miri_alloc_pages(DST, 1);
        hand_over(DST, 0x1000);
        rng_request(bar, DST, 16);
        assert_eq!(used_idx(), 1);
        assert_eq!(RUNS.load(Ordering::SeqCst), 0);
        // With vector 0 it arrives.
        bar_write(bar, 0x1a, 2, 0);
        assert_eq!(bar_read(bar, 0x1a, 2), 0);
        rng_request(bar, DST, 16);
        assert_eq!(RUNS.load(Ordering::SeqCst), 1);
    }
}
