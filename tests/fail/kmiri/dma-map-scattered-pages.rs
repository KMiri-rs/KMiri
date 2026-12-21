//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-rng.toml -Zmiri-permissive-provenance
//@error-in-other-file: has not handed the byte at 0x4013000

//! The kernel hands over two pages that are contiguous for it, but not in
//! physical memory, on a machine that does not translate the addresses the
//! devices use. The device goes on into the memory after the first page,
//! which is not the second.

#[path = "../../../dev/test_utils/scattered_pages.rs"]
mod scattered_pages;
#[path = "../../../dev/test_utils/virtio_rng.rs"]
mod utils;

use scattered_pages::*;
use utils::*;

fn main() {
    unsafe {
        init_device();
        map_scattered_pages();
        kern_miri_dma_map(A, at(PAGES), 0x2000, 1);
        // Notifies the device.
        request(0, A + 0x1000 - 8, 16);
    }
}
