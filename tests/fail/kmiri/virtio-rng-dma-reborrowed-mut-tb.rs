//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-rng.toml -Zmiri-permissive-provenance -Zmiri-tree-borrows

//! A driver hands the device the address of a buffer it holds as `&mut`,
//! then keeps using the `&mut` it got by passing that one on. The device
//! writes the buffer by DMA, through no pointer of the driver's: as a write
//! through a pointer cast from the address, it invalidates the `&mut`, and
//! the read through it is undefined behavior (the shape of Tock's virtio
//! queues before tock/tock#4702).

#[path = "../../../dev/test_utils/virtio_rng.rs"]
mod utils;

use utils::*;

static mut BUF: [u8; 32] = [0; 32];

#[inline(never)]
fn keep(buf: &mut [u8; 32]) -> &mut [u8; 32] {
    buf
}

fn main() {
    unsafe {
        init_device();
        // The driver hands the buffer to the device, and takes it back once
        // the request is done.
        let handed = (&raw mut BUF).cast::<u8>();
        kern_miri_dma_map(handed.addr() - KERNEL, handed, 32, 1);
        let buf = &mut *(&raw mut BUF);
        let addr = buf.as_mut_ptr().addr() - KERNEL;
        let kept = keep(buf);
        request(0, addr, 32);
        kern_miri_dma_unmap(handed.addr() - KERNEL, 32);
        std::hint::black_box(kept[0]); //~ ERROR: Undefined Behavior
    }
}
