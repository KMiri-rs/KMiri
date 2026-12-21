//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-gpu.toml -Zmiri-permissive-provenance -Zmiri-tree-borrows

//! A driver gives the device a frame buffer it keeps as `&mut` and draws
//! through, as a resource's backing. A transfer makes the device read the
//! buffer by DMA, through no pointer of the driver's: as a read through a
//! pointer cast from the address, it freezes the `&mut` where the driver has
//! written, and the next drawing there is undefined behavior.
//!
//! Stacked Borrows does not report it: after an access through a pointer
//! cast from an address it forgets the stack, and accepts the `&mut` again.

#[path = "../../../dev/test_utils/virtio_gpu.rs"]
mod utils;

use utils::*;

static mut FRAME: [u32; 256] = [0; 256];

fn main() {
    unsafe {
        init_device();
        // The driver hands the frame buffer to the device, and takes it back
        // once the transfer is done.
        let handed = (&raw mut FRAME).cast::<u8>();
        kern_miri_dma_map(handed.addr() - KERNEL, handed, 1024, 0);
        let frame = &mut *(&raw mut FRAME);
        frame[0] = 0xff03_0201;
        let addr = frame.as_mut_ptr().addr() - KERNEL;
        assert_eq!(simple(&create_2d(1, 1, 16, 16)), OK);
        assert_eq!(simple(&attach(1, addr, 1024)), OK);
        assert_eq!(simple(&transfer([0, 0, 16, 16], 0, 1)), OK);
        kern_miri_dma_unmap(handed.addr() - KERNEL, 1024);
        frame[0] = 0xff09_0000; //~ ERROR: Undefined Behavior
    }
}
