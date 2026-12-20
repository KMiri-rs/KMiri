//@error-in-other-file: the kernel registered no interrupt entry
//@compile-flags: -Zkmiri-toml=dev/test_utils/ioapic-virtio-blk.toml -Zmiri-permissive-provenance

//! A device interrupt that arrives while the kernel has interrupts on but
//! registered no interrupt entry (`kern_miri_register_irq_entry`) has nowhere
//! to go. On hardware the CPU would take it through whatever its interrupt
//! table holds; KMiri reports it.

#[path = "../../../dev/test_utils/virtio_blk.rs"]
mod utils;
#[path = "../../../dev/test_utils/ioapic_util.rs"]
mod ioapic_util;

use ioapic_util::*;
use utils::*;

fn main() {
    unsafe {
        init_device();
        kern_miri_alloc_pages(DST, 1);
        hand_over(DST, 0x1000);
        // Pin 16, the line of the block device, to vector 0x30 of CPU 0.
        ioapic_write(rte(16) + 1, 0);
        ioapic_write(rte(16), 0x30);
        request(T_IN, 1, DST);
    }
}
