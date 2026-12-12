//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-console.toml -Zmiri-permissive-provenance
//@error-in-other-file: the transmit chain at 0

//! The buffers of the transmit queue are read by the device: a
//! device-writable one there is refused (by rust-vmm's `virtio-console`).

#[path = "../../../dev/test_utils/virtio_console.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        init_device(F_VERSION_1);
        offer(TRANSMITQ, 0, BUFFERS, 8, true, TRANSMITQ);
    }
}
