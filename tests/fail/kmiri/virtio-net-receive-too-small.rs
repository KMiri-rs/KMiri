//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-net.toml -Zmiri-permissive-provenance
//@error-in-other-file: does not fit in the 32 bytes of the receive chain

//! A frame that does not fit in the receive chain the driver offers would
//! be spread over several with VIRTIO_NET_F_MRG_RXBUF, and dropped without:
//! neither is modelled, so it is reported.

#[path = "../../../dev/test_utils/virtio_net.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        init_net(F_VERSION_1 | F_MAC, &[RECEIVEQ, TRANSMITQ]);
        transmit(0, 0, &frame(60, 1));
        offer(RECEIVEQ, 0, RECV, 32, true, RECEIVEQ);
    }
}
