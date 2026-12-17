//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-keyboard.toml -Zmiri-permissive-provenance
//@error-in-other-file: virtio queue with invalid size: 3

//! A split virtqueue's size is a power of 2 (VIRTIO 1.3, 2.7): a driver that
//! gives the event queue 3 entries, as Tock's does, is reported.

#[path = "../../../dev/test_utils/virtio_console.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        prepare_paging();
        reg_write(0x070, 4, 0);
        reg_write(0x070, 4, 1);
        reg_write(0x070, 4, 1 | 2);
        reg_write(0x024, 4, 1);
        reg_write(0x020, 4, 1);
        reg_write(0x070, 4, 1 | 2 | 8);
        reg_write(0x030, 4, 0);
        reg_write(0x038, 4, 3);
    }
}
