//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-net.toml -Zmiri-permissive-provenance
//@error-in-other-file: a command needs a header of 2 bytes and a status byte

//! A control command without a device-writable buffer for its status is
//! reported (QEMU marks the device broken). The control queue works whether
//! or not the driver accepted VIRTIO_NET_F_CTRL_VQ, as on QEMU.

#[path = "../../../dev/test_utils/virtio_net.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        init_net(F_VERSION_1 | F_MAC, &[RECEIVEQ, TRANSMITQ, CONTROLQ]);
        offer(CONTROLQ, 0, SEND, 8, false, CONTROLQ);
    }
}
