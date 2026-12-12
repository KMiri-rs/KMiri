//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-console.toml -Zmiri-permissive-provenance
//@error-in-other-file: which the device offers as on QEMU but KMiri does not model

//! The console offers VIRTIO_CONSOLE_F_MULTIPORT, as QEMU's does, but only
//! port 0 is modelled: a driver that accepts the feature is reported.

#[path = "../../../dev/test_utils/virtio_console.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        init_device(F_VERSION_1 | F_MULTIPORT);
    }
}
