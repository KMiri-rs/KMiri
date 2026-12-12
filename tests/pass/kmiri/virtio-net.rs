//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-net.toml -Zmiri-permissive-provenance

//! A virtio network device whose peer is a wire back to itself: a frame the
//! driver transmits arrives in a receive buffer, behind a header that says it
//! is in one buffer. A frame waits in the device while the driver has no
//! receive buffer for it.

#[path = "../../../dev/test_utils/virtio_net.rs"]
mod utils;

use std::hint::spin_loop;

use utils::*;

fn main() {
    unsafe {
        init_net(F_VERSION_1 | F_MAC | F_STATUS, &[RECEIVEQ, TRANSMITQ]);

        // The configuration space: QEMU's default address, the link is up,
        // and all ones where a feature the device does not offer has a field.
        assert_eq!(get(DEVICE + CONFIG, 6), [0x52, 0x54, 0x00, 0x12, 0x34, 0x56]);
        assert_eq!(reg_read(CONFIG + 6, 2), 1, "status: VIRTIO_NET_S_LINK_UP");
        assert_eq!(reg_read(CONFIG + 8, 2), 0xffff, "max_virtqueue_pairs: not offered");

        // A receive buffer is ready: the frame comes back into it, without
        // another notification.
        offer(RECEIVEQ, 0, RECV, 1526, true, RECEIVEQ);
        assert_eq!(used_idx(RECEIVEQ), 0);
        let first = frame(60, 1);
        transmit(0, 0, &first);
        assert_eq!(used_idx(TRANSMITQ), 1);
        assert_eq!(used(TRANSMITQ, 0), (0, 0));
        while used_idx(RECEIVEQ) == 0 {
            spin_loop();
        }
        assert_eq!(used(RECEIVEQ, 0), (0, (HEADER_LEN + 60) as u32));
        let mut header = [0u8; HEADER_LEN];
        header[10] = 1;
        assert_eq!(get(RECV, HEADER_LEN), header, "no offload, one buffer");
        assert_eq!(get(RECV + HEADER_LEN, 60), first);

        // No receive buffer: two frames wait, and arrive in order when the
        // driver offers buffers, the second of them only then.
        let second = frame(64, 2);
        transmit(1, 0, &second);
        let third = frame(1514, 3);
        transmit(2, 0, &third);
        assert_eq!(used_idx(TRANSMITQ), 3);
        for _ in 0..100 {
            spin_loop();
        }
        assert_eq!(used_idx(RECEIVEQ), 1);
        offer(RECEIVEQ, 1, RECV, 1526, true, RECEIVEQ);
        assert_eq!(used_idx(RECEIVEQ), 2);
        assert_eq!(used(RECEIVEQ, 1), (1, (HEADER_LEN + 64) as u32));
        assert_eq!(get(RECV + HEADER_LEN, 64), second);
        offer(RECEIVEQ, 2, RECV, 1526, true, RECEIVEQ);
        assert_eq!(used_idx(RECEIVEQ), 3);
        assert_eq!(used(RECEIVEQ, 2), (2, (HEADER_LEN + 1514) as u32));
        assert_eq!(get(RECV + HEADER_LEN, 1514), third);

        // A reset drops what waits.
        transmit(3, 0, &first);
        reset_net(F_VERSION_1 | F_MAC | F_STATUS | F_MRG_RXBUF, &[RECEIVEQ, TRANSMITQ]);
        offer(RECEIVEQ, 0, RECV, 1526, true, RECEIVEQ);
        for _ in 0..100 {
            spin_loop();
        }
        assert_eq!(used_idx(RECEIVEQ), 0);
    }
}
