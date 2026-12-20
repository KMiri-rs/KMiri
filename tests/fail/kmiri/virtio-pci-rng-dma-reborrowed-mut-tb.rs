//@compile-flags: -Zkmiri-toml=dev/test_utils/pci.toml -Zmiri-permissive-provenance -Zmiri-tree-borrows

//! A driver hands the device the address of a buffer it holds as `&mut`,
//! then keeps using the `&mut` it got by passing that one on. The device
//! writes the buffer by DMA, through no pointer of the driver's: as a write
//! through a pointer cast from the address, it invalidates the `&mut`, and
//! the read through it is undefined behavior. This is the same driver bug as
//! in `virtio-rng-dma-reborrowed-mut`, with the device on the PCI transport.

#[path = "../../../dev/test_utils/pci_util.rs"]
mod utils;

use utils::*;

static mut BUF: [u8; 32] = [0; 32];

#[inline(never)]
fn keep(buf: &mut [u8; 32]) -> &mut [u8; 32] {
    buf
}

fn main() {
    unsafe {
        let bar = init_device(SLOT_RNG as usize);
        // The driver hands the buffer to the device, and takes it back once
        // the request is done.
        let handed = (&raw mut BUF).cast::<u8>();
        kern_miri_dma_map(handed, 32, 1);
        let buf = &mut *(&raw mut BUF);
        let addr = buf.as_mut_ptr().addr() - KERNEL;
        let kept = keep(buf);
        rng_request(bar, addr, 32);
        kern_miri_dma_unmap(handed, 32);
        std::hint::black_box(kept[0]); //~ ERROR: Undefined Behavior
    }
}
