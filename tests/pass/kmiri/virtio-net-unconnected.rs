//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-net-unconnected.toml -Zmiri-permissive-provenance

//! A virtio network device with nothing connected (`peer = "none"`) and the
//! MAC address of its config entry: the device takes the frames the driver
//! transmits, and nothing arrives.

#[path = "../../../dev/test_utils/virtio_net.rs"]
mod utils;

use std::hint::spin_loop;

use utils::*;

fn main() {
    unsafe {
        init_net(F_VERSION_1 | F_MAC, &[RECEIVEQ, TRANSMITQ]);
        assert_eq!(get(DEVICE + CONFIG, 6), [0x02, 0, 0, 0, 0, 0x01]);

        offer(RECEIVEQ, 0, RECV, 1526, true, RECEIVEQ);
        transmit(0, 0, &frame(60, 1));
        assert_eq!(used_idx(TRANSMITQ), 1);
        for _ in 0..100 {
            spin_loop();
        }
        assert_eq!(used_idx(RECEIVEQ), 0);
    }
}
