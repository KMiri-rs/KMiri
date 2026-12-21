//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-blk.toml -Zmiri-permissive-provenance

//! To a kernel that hands memory to devices, the devices are a party to data
//! races. The kernel reads what a device wrote, and writes what a device
//! read, without a data race after it synchronized with the devices:
//!
//! - by taking the memory back;
//! - by loading from a register of the device;
//! - by a volatile access to the memory, which also lets the device read what
//!   that access wrote;
//! - by an atomic access to the memory, which loads what the device wrote
//!   last.

#[path = "../../../dev/test_utils/virtio_blk_dma_map.rs"]
mod utils;

use utils::*;

use std::sync::atomic::{AtomicU8, Ordering};

static mut BUF: [u8; 512] = [0; 512];

fn main() {
    unsafe {
        init_mapped_device();
        let buf = (&raw mut BUF).cast::<u8>();
        let paddr = buf.addr() - KERNEL;

        kern_miri_dma_map(paddr, buf, 512, FROM_DEVICE);
        assert_eq!(request(T_IN, 1, paddr), 0);
        kern_miri_dma_unmap(paddr, 512);
        assert_eq!(buf.read(), disk_byte(512));
        buf.write(1);

        kern_miri_dma_map(paddr, buf, 512, BOTH);
        assert_eq!(request(T_IN, 2, paddr), 0);
        assert_eq!(reg_read(0x060), 1, "used buffer notification");
        assert_eq!(buf.read(), disk_byte(1024));
        buf.write(2);

        assert_eq!(request(T_IN, 3, paddr), 0);
        assert_eq!(buf.read_volatile(), disk_byte(1536));
        assert_eq!(buf.add(1).read(), disk_byte(1537));

        buf.write_volatile(0x77);
        assert_eq!(request(T_OUT, 2, paddr), 0);

        let atomic = AtomicU8::from_ptr(buf.add(2));
        atomic.store(0x55, Ordering::Relaxed);
        assert_eq!(request(T_OUT, 3, paddr), 0);
        assert_eq!(request(T_IN, 1, paddr), 0);
        assert_eq!(atomic.load(Ordering::Relaxed), disk_byte(514));
        assert_eq!(request(T_IN, 3, paddr), 0);
        assert_eq!(atomic.load(Ordering::Relaxed), 0x55);
        assert_eq!(buf.read(), 0x77);
        kern_miri_dma_unmap(paddr, 512);
    }
}
