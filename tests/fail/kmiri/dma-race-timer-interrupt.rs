//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-blk.toml -Zmiri-permissive-provenance

//! A timer interrupt says nothing about what a device has done: the kernel takes one
//! between the device's read of a buffer and its own write to it, which still
//! are a data race.

#[path = "../../../dev/test_utils/virtio_blk_dma_map.rs"]
mod utils;
#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::sync::atomic::{AtomicUsize, Ordering};

use utils::*;

static mut BUF: [u8; 512] = [0; 512];
static RUNS: AtomicUsize = AtomicUsize::new(0);

fn entry(_kind: u32, _line: u32) {
    irq::stop_timer();
    RUNS.fetch_add(1, Ordering::Relaxed);
}

fn main() {
    irq::register_entry(entry);
    unsafe {
        init_mapped_device();
        let buf = (&raw mut BUF).cast::<u8>();
        kern_miri_dma_map(buf.addr() - KERNEL, buf, 512, TO_DEVICE);
        assert_eq!(request(T_OUT, 1, buf.addr() - KERNEL), 0);
        irq::set_timer(irq::now() + 1);
        irq::halt();
        assert_eq!(RUNS.load(Ordering::Relaxed), 1);
        buf.write(1); //~ ERROR: Data race detected
    }
}
