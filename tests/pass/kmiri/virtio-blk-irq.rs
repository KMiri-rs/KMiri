//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-blk.toml -Zmiri-permissive-provenance

//! The interrupt line of the virtio block device (`irq = 16`): a used buffer
//! notification interrupts the CPU once the line is unmasked. Two of them
//! while interrupts are off are one interrupt, as the line only says that the
//! device's interrupt status is not 0.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/virtio_blk.rs"]
mod utils;

use std::sync::atomic::{AtomicUsize, Ordering};

use utils::*;

const LINE: u32 = 16;
static RUNS: AtomicUsize = AtomicUsize::new(0);

fn entry(kind: u32, line: u32) {
    assert_eq!((kind, line), (irq::LINE, LINE));
    unsafe {
        assert_eq!(reg_read(0x060), 1, "used buffer notification");
        reg_write(0x064, 1);
    }
    irq::ack_line(LINE);
    RUNS.fetch_add(1, Ordering::SeqCst);
}

fn runs() -> usize {
    RUNS.load(Ordering::SeqCst)
}

fn main() {
    irq::register_entry(entry);
    irq::enable();
    unsafe {
        init_device();
        let data = DST;
        kern_miri_alloc_pages(data, 1);
        hand_over(data, 0x1000);

        assert_eq!(request(T_IN, 1, data), 0);
        assert_eq!(runs(), 0, "a line starts masked");
        irq::unmask_line(LINE);
        std::hint::black_box(());
        assert_eq!(runs(), 1);

        let guard = irq::IrqGuard::new();
        assert_eq!(request(T_IN, 1, data), 0);
        assert_eq!(request(T_IN, 2, data), 0);
        assert_eq!(runs(), 1, "interrupts are off");
        drop(guard);
        assert_eq!(runs(), 2);

        assert_eq!(request(T_IN, 1, data), 0);
        assert_eq!(runs(), 3);
    }
}
