//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-net.toml -Zmiri-permissive-provenance
//@error-in-other-file: only exists with VIRTIO_NET_F_CTRL_VQ

//! Without VIRTIO_NET_F_CTRL_VQ there is no control queue: a notification
//! of queue 2 is reported.

#[path = "../../../dev/test_utils/virtio_net.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        init_net(F_VERSION_1 | F_MAC, &[RECEIVEQ, TRANSMITQ, CONTROLQ]);
        offer(CONTROLQ, 0, SEND, 8, false, CONTROLQ);
    }
}
