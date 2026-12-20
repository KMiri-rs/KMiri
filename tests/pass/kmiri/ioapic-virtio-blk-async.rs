//@compile-flags: -Zkmiri-toml=dev/test_utils/ioapic-virtio-blk-async.toml -Zmiri-permissive-provenance

//! A virtio block device with `delay = 1000` completes a request on its own,
//! 1000 ticks of the machine's time after the driver notifies it, and signals
//! the completion through pin 16 of the I/O APIC, as a real device does:
//!
//! - Right after the notifying store nothing has happened yet: the used ring,
//!   the status byte and the data buffer are as the driver left them.
//! - A CPU that waits for an interrupt is woken by the completion: time jumps
//!   to it, the device fills the buffer and the used ring, and the interrupt
//!   entry runs once.
//! - A CPU that polls with interrupts disabled sees the request complete once
//!   enough basic blocks have run, and takes the interrupt when it enables
//!   them.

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

fn used_idx() -> u16 {
    unsafe { phys::<u16>(USED + 2).read_volatile() }
}

/// Checks that the buffer at `data` holds `sector` and that the request
/// completed with status 0.
unsafe fn check_read(sector: usize, data: usize) {
    unsafe {
        assert_eq!(phys::<u8>(STATUS).read_volatile(), 0);
        for i in 0..512 {
            assert_eq!(phys::<u8>(data + i).read_volatile(), disk_byte(512 * sector + i));
        }
    }
}

fn main() {
    irq::register_entry(entry);
    unsafe {
        init_device();
        let data = DST;
        kern_miri_alloc_pages(data, 1);
        zero_frames(data, 1);
        hand_over(data, 0x1000);
        ioapic_write(rte(PIN) + 1, 0);
        ioapic_write(rte(PIN), u32::from(VECTOR));

        irq::disable();
        let idx = submit(T_IN, 1, data);
        notify();
        assert_eq!(used_idx(), idx, "not completed yet");
        assert_eq!(phys::<u8>(STATUS).read_volatile(), 0xff);
        assert_eq!(phys::<u8>(data + 1).read_volatile(), 0);
        irq::halt();
        assert_eq!(runs(), 1);
        assert_eq!(used_idx(), idx.wrapping_add(1));
        check_read(1, data);
        reg_write(0x064, 1);

        irq::disable();
        let idx = submit(T_IN, 2, data);
        notify();
        let mut polls = 0;
        while used_idx() == idx {
            polls += 1;
        }
        assert!(polls > 1, "the request took time");
        assert_eq!(runs(), 1, "interrupts are disabled");
        irq::enable();
        assert_eq!(runs(), 2);
        check_read(2, data);
    }
}
