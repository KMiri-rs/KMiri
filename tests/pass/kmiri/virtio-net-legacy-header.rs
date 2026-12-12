//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-net.toml -Zmiri-permissive-provenance

//! A driver that accepts neither VIRTIO_F_VERSION_1 nor VIRTIO_NET_F_MRG_RXBUF
//! uses the legacy packet header, 10 bytes without `num_buffers`, as on QEMU:
//! the frame starts after 10 bytes in what it transmits and in what it
//! receives.

#[path = "../../../dev/test_utils/virtio_net.rs"]
mod utils;

use std::hint::spin_loop;

use utils::*;

/// The length of `struct virtio_net_hdr`.
const LEGACY_HEADER_LEN: usize = 10;

fn main() {
    unsafe {
        init_net(F_MAC, &[RECEIVEQ, TRANSMITQ]);
        offer(RECEIVEQ, 0, RECV, 1526, true, RECEIVEQ);

        let sent = frame(60, 1);
        let mut packet = vec![0u8; LEGACY_HEADER_LEN];
        packet.extend_from_slice(&sent);
        put(SEND, &packet);
        offer(TRANSMITQ, 0, SEND, packet.len() as u32, false, TRANSMITQ);
        while used_idx(RECEIVEQ) == 0 {
            spin_loop();
        }
        assert_eq!(used(RECEIVEQ, 0), (0, (LEGACY_HEADER_LEN + 60) as u32));
        assert_eq!(get(RECV, LEGACY_HEADER_LEN), [0; LEGACY_HEADER_LEN]);
        assert_eq!(get(RECV + LEGACY_HEADER_LEN, 60), sent);
    }
}
