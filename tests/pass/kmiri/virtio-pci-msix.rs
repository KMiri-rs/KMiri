//@compile-flags: -Zkmiri-toml=dev/test_utils/pci.toml -Zmiri-permissive-provenance

//! MSI-X of a virtio PCI device, as QEMU's `virtio-rng-pci` has it:
//!
//! - The capability (ID 0x11) is the last of the list, at 0x98: two vectors,
//!   the table at offset 0 of BAR 1 (a 4 KiB 32-bit BAR, the first one the
//!   machine assigns, at 0xfebd0000) and the pending bit array at 0x800.
//!   Only the enable and function mask bits of the message control register
//!   are writable.
//! - The table starts with every entry masked. The device raises the vector
//!   the driver gave its queue (`queue_msix_vector`; a number that is not one
//!   of its two becomes 0xffff, "no vector") by writing the entry's message:
//!   the local APIC of the CPU named by the address gets the vector in the
//!   data.
//! - A vector raised while its entry is masked, while the function is masked
//!   or while MSI-X is disabled is not delivered and (when MSI-X is enabled)
//!   sets its pending bit; the message goes out when the vector is unmasked.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/pci_util.rs"]
mod utils;

use std::sync::atomic::{AtomicUsize, Ordering};

use utils::*;

const VECTOR: u8 = 0x41;
static RUNS: AtomicUsize = AtomicUsize::new(0);

extern "Rust" fn entry(vector: u8) {
    assert_eq!(vector, VECTOR);
    RUNS.fetch_add(1, Ordering::SeqCst);
}

fn runs() -> usize {
    RUNS.load(Ordering::SeqCst)
}

const SLOT: usize = SLOT_RNG as usize;
const TABLE: usize = 0xfebd_0000;
const ENABLE: u32 = 1 << 15;
const FUNCTION_MASK: u32 = 1 << 14;

unsafe fn table_read(entry: usize, field: usize) -> u32 {
    unsafe { at(LINEAR + TABLE + 16 * entry + 4 * field).cast::<u32>().read_volatile() }
}

unsafe fn table_write(entry: usize, field: usize, value: u32) {
    unsafe { at(LINEAR + TABLE + 16 * entry + 4 * field).cast::<u32>().write_volatile(value.into()) }
}

unsafe fn pending() -> u32 {
    unsafe { at(LINEAR + TABLE + 0x800).cast::<u32>().read_volatile() }
}

fn main() {
    irq::register_entry(entry);
    unsafe {
        let bar = init_device(SLOT);
        let cap = 0x98;
        assert_eq!(ecam_read(SLOT, 0x34, 1), cap as u32, "the list starts with the last capability added");
        assert_eq!(ecam_read(SLOT, cap, 1), 0x11);
        assert_eq!(ecam_read(SLOT, cap + 1, 1), 0x84, "which links to the virtio capabilities");
        assert_eq!(find_cap(SLOT, 1), 0x40);
        assert_eq!(ecam_read(SLOT, cap + 2, 2), 1, "two vectors, disabled");
        assert_eq!(ecam_read(SLOT, cap + 4, 4), 1, "table: BAR 1, offset 0");
        assert_eq!(ecam_read(SLOT, cap + 8, 4), 0x801, "pending bit array: BAR 1, offset 0x800");
        assert_eq!(ecam_read(SLOT, 0x10 + 4, 4), TABLE as u32);
        ecam_write(SLOT, cap + 2, 2, 0xffff);
        assert_eq!(ecam_read(SLOT, cap + 2, 2), 0xc001, "enable, function mask");
        ecam_write(SLOT, cap + 2, 2, 0);

        for entry in 0..2 {
            assert_eq!(
                [table_read(entry, 0), table_read(entry, 1), table_read(entry, 2), table_read(entry, 3)],
                [0, 0, 0, 1],
                "masked after reset"
            );
        }
        assert_eq!(pending(), 0);
        // An 8-byte access is two 4-byte ones: the data and the vector control.
        assert_eq!(at(LINEAR + TABLE + 8).cast::<u64>().read_volatile(), 1 << 32);

        // The driver's vectors.
        bar_write(bar, 0x10, 2, 0);
        bar_write(bar, 0x16, 2, 0);
        bar_write(bar, 0x1a, 2, 5);
        assert_eq!(bar_read(bar, 0x1a, 2), 0xffff, "not a vector of the device");
        bar_write(bar, 0x1a, 2, 1);
        assert_eq!(bar_read(bar, 0x1a, 2), 1);
        assert_eq!(bar_read(bar, 0x10, 2), 0);
        table_write(1, 0, 0xfee0_0000);
        table_write(1, 1, 0);
        table_write(1, 2, VECTOR as u32);
        assert_eq!(table_read(1, 2), VECTOR as u32);

        irq::enable();
        let data = DST;
        kern_miri_alloc_pages(data, 1);
        hand_over(data, 0x1000);
        // MSI-X disabled: nothing is sent, nothing is pending.
        rng_request(bar, data, 16);
        assert_eq!(runs(), 0);
        assert_eq!(pending(), 0);
        assert_eq!(bar_read(bar, ISR, 1), 1);

        ecam_write(SLOT, cap + 2, 2, ENABLE);
        // Enabled, but the entry is masked: pending.
        rng_request(bar, data, 16);
        assert_eq!(runs(), 0);
        assert_eq!(pending(), 0b10);
        table_write(1, 3, 0);
        assert_eq!(runs(), 1, "unmasking sends it");
        assert_eq!(pending(), 0);
        rng_request(bar, data, 16);
        assert_eq!(runs(), 2);
        bar_read(bar, ISR, 1);

        // The function mask.
        ecam_write(SLOT, cap + 2, 2, ENABLE | FUNCTION_MASK);
        rng_request(bar, data, 16);
        assert_eq!(runs(), 2);
        assert_eq!(pending(), 0b10);
        ecam_write(SLOT, cap + 2, 2, ENABLE);
        assert_eq!(runs(), 3);
        assert_eq!(pending(), 0);

        // A queue without a vector sends nothing.
        bar_write(bar, 0x1a, 2, 0xffff);
        rng_request(bar, data, 16);
        assert_eq!(runs(), 3);
        assert_eq!(pending(), 0);

        // A device reset (a write of 0 to the status) clears the pending
        // bits; unmasking afterwards sends nothing.
        bar_write(bar, 0x1a, 2, 1);
        table_write(1, 3, 1);
        rng_request(bar, data, 16);
        assert_eq!(pending(), 0b10);
        bar_write(bar, 0x14, 1, 0);
        assert_eq!(pending(), 0);
        table_write(1, 3, 0);
        assert_eq!(runs(), 3);
    }
}
