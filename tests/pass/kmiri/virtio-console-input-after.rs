//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-console-after.toml -Zmiri-permissive-provenance

//! The input of this console arrives once the driver has transmitted "> ".
//! A receive buffer offered before stays available; when the input arrives,
//! the device fills it without another notification, and raises its line.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/virtio_console.rs"]
mod utils;

use std::hint::spin_loop;

use utils::*;

fn main() {
    unsafe {
        init_device(F_VERSION_1);

        offer(RECEIVEQ, 0, BUFFERS + 0x200, 8, true, RECEIVEQ);
        assert_eq!(used_idx(RECEIVEQ), 0);

        put(BUFFERS, b"login");
        offer(TRANSMITQ, 0, BUFFERS, 5, false, TRANSMITQ);
        assert_eq!(used_idx(RECEIVEQ), 0);

        // The text may be split over buffers.
        put(BUFFERS + 0x100, b">");
        offer(TRANSMITQ, 1, BUFFERS + 0x100, 1, false, TRANSMITQ);
        put(BUFFERS + 0x110, b" ");
        offer(TRANSMITQ, 2, BUFFERS + 0x110, 1, false, TRANSMITQ);
        while used_idx(RECEIVEQ) == 0 {
            spin_loop();
        }
        assert_eq!(used(RECEIVEQ, 0), (0, 5));
        assert_eq!(get(BUFFERS + 0x200, 5), b"root\n");

        // The next input, a second after this one (`delay`).
        offer(RECEIVEQ, 1, BUFFERS + 0x210, 8, true, RECEIVEQ);
        assert_eq!(used_idx(RECEIVEQ), 1);
        reg_write(0x064, 4, 1);
        irq::unmask_line(8);
        irq::wait();
        assert!(irq::now() >= 1_000_000_000);
        assert_eq!(used(RECEIVEQ, 1), (1, 3));
        assert_eq!(get(BUFFERS + 0x210, 3), b"ls\n");
    }
}
