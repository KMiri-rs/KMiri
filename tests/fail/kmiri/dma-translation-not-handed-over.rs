//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-rng-translated.toml -Zmiri-permissive-provenance
//@error-in-other-file: a device tried to write 16 bytes at device address

//! On a machine that translates the addresses the devices use, a device does
//! not reach memory that the kernel did not hand to it: the access is blocked.
//! Here the driver gave the device the physical address of an immutable
//! static. No memory is written, so this is no undefined behavior.

#[path = "../../../dev/test_utils/virtio_rng.rs"]
mod utils;

use utils::*;

static VICTIM: [u8; 16] = [0; 16];

fn main() {
    unsafe {
        init_device_with(1 << 32 | 1 << 33, 0x10_0000_0000);
        // Notifies the device.
        request(0, (&raw const VICTIM).addr() - KERNEL, 16);
    }
}
