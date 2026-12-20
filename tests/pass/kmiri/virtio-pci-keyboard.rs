//@compile-flags: -Zkmiri-toml=dev/test_utils/pci-keyboard.toml -Zmiri-permissive-provenance

//! A virtio keyboard on PCI, as QEMU's `virtio-keyboard-pci`: a keyboard
//! controller by its class, and once the driver has set DRIVER_OK, a write to
//! its configuration space raises the configuration vector (`msix_config`)
//! and sets both bits of the ISR status.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/pci_util.rs"]
mod utils;

use std::sync::atomic::{AtomicUsize, Ordering};

use utils::*;

const VECTOR: u8 = 0x42;
static RUNS: AtomicUsize = AtomicUsize::new(0);

extern "Rust" fn entry(vector: u8) {
    assert_eq!(vector, VECTOR);
    RUNS.fetch_add(1, Ordering::SeqCst);
}

fn runs() -> usize {
    RUNS.load(Ordering::SeqCst)
}

const SLOT: usize = 1;
/// The MSI-X table, at offset 0 of BAR 1, the first BAR the machine assigns.
const TABLE: usize = 0xfebd_0000;
const MSIX_CAP: usize = 0x98;
const ENABLE: u32 = 1 << 15;
const NO_VECTOR: u64 = 0xffff;

unsafe fn table_write(entry: usize, field: usize, value: u32) {
    unsafe { at(LINEAR + TABLE + 16 * entry + 4 * field).cast::<u32>().write_volatile(value.into()) }
}

fn main() {
    irq::register_entry(entry);
    unsafe {
        let bar = init_device(SLOT);
        assert_eq!(ecam_read(SLOT, 0, 4), 0x1052_1af4, "virtio device 18");
        assert_eq!(ecam_read(SLOT, 8, 4) >> 8, 0x09_00_00, "class: keyboard controller");
        assert_eq!(bar_read(bar, 0x12, 2), 2, "num_queues");
        bar_write(bar, 0x16, 2, 1);
        assert_eq!(bar_read(bar, 0x18, 2), 64, "the status queue's size");
        assert_eq!(ecam_read(SLOT, MSIX_CAP, 1), 0x11);
        assert_eq!(ecam_read(SLOT, MSIX_CAP + 2, 2), 1, "two vectors");

        // The configuration vector is 0, whose message sends VECTOR.
        assert_eq!(bar_read(bar, 0x10, 2), NO_VECTOR);
        bar_write(bar, 0x10, 2, 0);
        assert_eq!(bar_read(bar, 0x10, 2), 0);
        table_write(0, 0, 0xfee0_0000);
        table_write(0, 1, 0);
        table_write(0, 2, VECTOR.into());
        table_write(0, 3, 0);
        ecam_write(SLOT, MSIX_CAP + 2, 2, ENABLE);
        irq::enable();

        // Selecting the name: two writes, two notifications.
        let generation = bar_read(bar, 0x15, 1);
        bar_write(bar, DEVICE_CFG, 1, 1);
        assert_eq!(runs(), 1);
        bar_write(bar, DEVICE_CFG + 1, 1, 0);
        assert_eq!(runs(), 2);
        assert_eq!(bar_read(bar, 0x15, 1), (generation + 2) & 0xff, "config_generation");
        assert_eq!(bar_read(bar, ISR, 1), 3);
        assert_eq!(bar_read(bar, DEVICE_CFG + 2, 1), 21, "the name's size");
        let name: Vec<u8> = (0..21).map(|i| bar_read(bar, DEVICE_CFG + 8 + i, 1) as u8).collect();
        assert_eq!(name, b"QEMU Virtio Keyboard\0");
        assert_eq!(runs(), 2, "reads notify nothing");

        // Without a configuration vector, only the ISR status shows it.
        bar_write(bar, 0x10, 2, NO_VECTOR);
        bar_write(bar, DEVICE_CFG, 1, 1);
        assert_eq!(runs(), 2);
        assert_eq!(bar_read(bar, ISR, 1), 3);
    }
}
