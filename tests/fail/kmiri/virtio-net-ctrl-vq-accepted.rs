//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-net.toml -Zmiri-permissive-provenance
//@error-in-other-file: which the device offers as on QEMU but KMiri does not model

//! The device offers VIRTIO_NET_F_CTRL_VQ, as QEMU's does, but the control
//! queue is not modelled: a driver that accepts the feature is reported.

#[path = "../../../dev/test_utils/virtio_net.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        init_net(F_VERSION_1 | F_MAC | F_CTRL_VQ, &[RECEIVEQ, TRANSMITQ, CONTROLQ]);
    }
}
