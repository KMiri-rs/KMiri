//@compile-flags: -Zkmiri-toml=dev/test_utils/ioapic-virtio-blk.toml -Zmiri-permissive-provenance

//! The I/O APIC of `[ioapic]` routes the line of the virtio block device
//! (`irq = 16`) to a vector of a CPU, as QEMU's I/O APIC does:
//!
//! - Its registers read as QEMU's: version 0x20 with 24 pins, and every
//!   redirection entry masked after reset. Writes to the read-only delivery
//!   status and remote IRR bits are ignored.
//! - With pin 16 unmasked (edge, fixed, physical destination CPU 0), a used
//!   buffer notification of the device delivers the entry's vector.
//! - Two notifications while interrupts are disabled deliver the vector once:
//!   the local APIC holds one request per vector.
//! - A masked pin delivers nothing, and unmasking it later does not deliver
//!   the notification made while it was masked: an edge is not latched.

#[path = "../../../dev/test_utils/virtio_blk.rs"]
mod utils;
#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/ioapic_util.rs"]
mod ioapic_util;

use std::sync::atomic::{AtomicUsize, Ordering};

use ioapic_util::*;
use utils::*;

const VECTOR: u8 = 0x30;
const PIN: u32 = 16;
static RUNS: AtomicUsize = AtomicUsize::new(0);

extern "Rust" fn entry(vector: u8) {
    assert_eq!(vector, VECTOR);
    RUNS.fetch_add(1, Ordering::SeqCst);
}

fn runs() -> usize {
    RUNS.load(Ordering::SeqCst)
}

fn main() {
    irq::register_entry(entry);
    unsafe {
        init_device();
        assert_eq!(ioapic_read(1), 0x0017_0020, "version 0x20, 24 pins");
        for pin in 0..24 {
            assert_eq!(ioapic_read(rte(pin)), 1 << 16, "masked after reset");
        }
        let data = DST;
        kern_miri_alloc_pages(data, 1);
        hand_over(data, 0x1000);

        ioapic_write(rte(PIN) + 1, 0);
        ioapic_write(rte(PIN), u32::from(VECTOR) | 1 << 12 | 1 << 14);
        assert_eq!(ioapic_read(rte(PIN)), u32::from(VECTOR), "read-only bits");

        let guard = irq::IrqGuard::new();
        assert_eq!(request(T_IN, 1, data), 0);
        assert_eq!(runs(), 0, "interrupts are disabled");
        drop(guard);
        assert_eq!(runs(), 1);
        reg_write(0x064, 1);

        let guard = irq::IrqGuard::new();
        assert_eq!(request(T_IN, 1, data), 0);
        reg_write(0x064, 1);
        assert_eq!(request(T_IN, 2, data), 0);
        reg_write(0x064, 1);
        drop(guard);
        assert_eq!(runs(), 2, "one request per vector");

        ioapic_write(rte(PIN), u32::from(VECTOR) | 1 << 16);
        assert_eq!(request(T_IN, 1, data), 0);
        reg_write(0x064, 1);
        ioapic_write(rte(PIN), u32::from(VECTOR));
        assert_eq!(runs(), 2, "masked, and the edge is not latched");

        assert_eq!(request(T_IN, 1, data), 0);
        assert_eq!(runs(), 3);
    }
}
