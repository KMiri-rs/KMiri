//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-net.toml -Zmiri-permissive-provenance
//@error-in-other-file: which the device offers as on QEMU but KMiri does not model

//! The device offers VIRTIO_NET_F_CTRL_VLAN, as QEMU's does, but not what
//! accepting it does (QEMU then empties the VLAN table): a driver that
//! accepts the feature is reported.

#[path = "../../../dev/test_utils/virtio_net.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        init_net(F_VERSION_1 | F_MAC | F_CTRL_VQ | F_CTRL_VLAN, &[RECEIVEQ, TRANSMITQ, CONTROLQ]);
    }
}
