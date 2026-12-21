//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-blk-async.toml -Zmiri-permissive-provenance

//! As `virtio-blk-dma-immutable-static.rs`, but the device completes the
//! request on its own, 100 ticks after the notification (`delay`), as a real
//! device does: it writes the immutable static then, while the driver polls
//! the used ring, and the report names the device.

#[path = "../../../dev/test_utils/virtio_blk.rs"]
mod utils;

use utils::*;

static VICTIM: [u8; 512] = [0; 512];

fn main() {
    unsafe {
        init_device();
        let victim = (&raw const VICTIM).addr() - KERNEL;
        // Handed to the device to write into: the driver's mistake.
        kern_miri_dma_map(victim, (&raw const VICTIM).cast_mut().cast(), 512, 1);
        let idx = submit(T_IN, 1, victim);
        notify();
        let used = phys::<u16>(USED + 2);
        while used.read_volatile() == idx {} //~ ERROR: read-only
    }
}
