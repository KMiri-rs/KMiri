//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-net.toml -Zmiri-permissive-provenance
//@error-in-other-file: asks for a checksum or segmentation offload

//! The device offers no checksum offload (VIRTIO_NET_F_CSUM), so a packet
//! whose header sets VIRTIO_NET_HDR_F_NEEDS_CSUM is reported.

#[path = "../../../dev/test_utils/virtio_net.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        init_net(F_VERSION_1 | F_MAC, &[RECEIVEQ, TRANSMITQ]);
        transmit(0, 1, &frame(60, 1));
    }
}
