//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-console.toml -Zmiri-permissive-provenance

//! A virtio console with one port: what the driver transmits goes to the
//! output, the input of the config arrives in the receive buffers the driver
//! offers, and an emergency write sends one byte.

#[path = "../../../dev/test_utils/virtio_console.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        init_device(F_VERSION_1 | F_EMERG_WRITE);

        // The configuration space: no size, 31 ports, no pending emergency write.
        assert_eq!(reg_read(CONFIG, 2), 0, "cols");
        assert_eq!(reg_read(CONFIG + 2, 2), 0, "rows");
        assert_eq!(reg_read(CONFIG + 4, 4), 31, "max_nr_ports");
        assert_eq!(reg_read(CONFIG + 8, 4), 0, "emerg_wr");

        // Transmit: two buffers, one notification each.
        put(BUFFERS, b"hello from the driver\n");
        offer(TRANSMITQ, 0, BUFFERS, 22, false, TRANSMITQ);
        assert_eq!(used_idx(TRANSMITQ), 1);
        assert_eq!(used(TRANSMITQ, 0), (0, 0));
        put(BUFFERS + 0x100, b"second line\n");
        offer(TRANSMITQ, 1, BUFFERS + 0x100, 12, false, TRANSMITQ);
        assert_eq!(used_idx(TRANSMITQ), 2);

        // Receive: the config's input is "hi\n". A buffer of two bytes gets
        // the first two, the next buffer the rest; a third one stays available.
        offer(RECEIVEQ, 0, BUFFERS + 0x200, 2, true, RECEIVEQ);
        assert_eq!(used_idx(RECEIVEQ), 1);
        assert_eq!(used(RECEIVEQ, 0), (0, 2));
        assert_eq!(get(BUFFERS + 0x200, 2), b"hi");
        offer(RECEIVEQ, 1, BUFFERS + 0x210, 8, true, RECEIVEQ);
        assert_eq!(used_idx(RECEIVEQ), 2);
        assert_eq!(used(RECEIVEQ, 1), (1, 1));
        assert_eq!(get(BUFFERS + 0x210, 1), b"\n");
        offer(RECEIVEQ, 2, BUFFERS + 0x220, 8, true, RECEIVEQ);
        assert_eq!(used_idx(RECEIVEQ), 2);

        // An emergency write sends the low byte; the field reads as 0 again.
        reg_write(CONFIG + 8, 4, u32::from(b'!'));
        assert_eq!(reg_read(CONFIG + 8, 4), 0);
        reg_write(CONFIG + 8, 4, u32::from(b'\n'));
    }
}
