//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-console.toml -Zmiri-permissive-provenance
//@error-in-other-file: only exist with VIRTIO_CONSOLE_F_MULTIPORT

//! Without VIRTIO_CONSOLE_F_MULTIPORT only the two queues of port 0 are in
//! use: a notification of the control queue is reported.

#[path = "../../../dev/test_utils/virtio_console.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        init_device_queues(F_VERSION_1, &[RECEIVEQ, TRANSMITQ, 2]);
        offer(2, 0, BUFFERS, 8, false, 2);
    }
}
