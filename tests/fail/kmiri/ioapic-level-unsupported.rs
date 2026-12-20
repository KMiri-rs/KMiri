//@compile-flags: -Zkmiri-toml=dev/test_utils/ioapic-virtio-blk.toml -Zmiri-permissive-provenance

//! KMiri's I/O APIC delivers edge-triggered interrupts in fixed or
//! lowest-priority mode to physical destinations. A masked entry may hold
//! anything, but unmasking a level-triggered one is reported as unsupported.

#[path = "../../../dev/test_utils/virtio_blk.rs"]
mod utils;
#[path = "../../../dev/test_utils/ioapic_util.rs"]
mod ioapic_util;

use ioapic_util::*;
use utils::*;

fn main() {
    unsafe {
        prepare_paging();
        ioapic_write(rte(16), 0x30 | 1 << 15 | 1 << 16);
        // Select the low half of the entry of pin 16, then unmask it.
        at(LINEAR + IOAPIC).cast::<u32>().write_volatile(rte(16).into());
        at(LINEAR + IOAPIC + 0x10).cast::<u32>().write_volatile(0x30 | 1 << 15); //~ ERROR: level-triggered
    }
}
