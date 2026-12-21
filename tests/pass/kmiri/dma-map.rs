//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-blk.toml -Zmiri-permissive-provenance

//! A kernel that hands memory to devices (`kern_miri_dma_map`): a device
//! accesses what was handed over, in the direction it was handed over.
//!
//! - A mutable static handed over for the device to write is read into, and
//!   handed over for the device to read is written to the disk. Its address
//!   is never exposed by the kernel: handing the pointer over exposes it.
//! - Untyped pages handed over both ways.
//! - A range handed over twice stays handed over until taken back twice.

#[path = "../../../dev/test_utils/virtio_blk_dma_map.rs"]
mod utils;

use utils::*;

static mut BUF: [u8; 512] = [0; 512];

fn main() {
    unsafe {
        init_mapped_device();

        let buf = (&raw mut BUF).cast::<u8>();
        let paddr = buf.addr() - KERNEL;
        kern_miri_dma_map(paddr, buf, 512, FROM_DEVICE);
        assert_eq!(request(T_IN, 1, paddr), 0);
        kern_miri_dma_unmap(paddr, 512);
        for i in 0..512 {
            assert_eq!(buf.add(i).read(), disk_byte(512 + i));
            buf.add(i).write(i as u8 ^ 0x5a);
        }

        kern_miri_dma_map(paddr, buf, 512, TO_DEVICE);
        assert_eq!(request(T_OUT, 3, paddr), 0);
        kern_miri_dma_unmap(paddr, 512);

        let data = DST;
        kern_miri_alloc_pages(data, 1);
        kern_miri_dma_map(data, phys(data), 0x1000, BOTH);
        kern_miri_dma_map(data, phys(data), 0x1000, BOTH);
        kern_miri_dma_unmap(data, 0x1000);
        assert_eq!(request(T_IN, 3, data), 0);
        for i in 0..512 {
            assert_eq!(phys::<u8>(data + i).read_volatile(), i as u8 ^ 0x5a);
        }
        assert_eq!(request(T_OUT, 2, data), 0);
        kern_miri_dma_unmap(data, 0x1000);
    }
}
