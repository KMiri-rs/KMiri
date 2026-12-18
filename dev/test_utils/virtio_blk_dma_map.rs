//! Shared fixture for the `dma-map` tests: the `virtio_blk` fixture and the
//! primitives with which a kernel hands memory to devices.

#![allow(dead_code)]

#[path = "virtio_blk.rs"]
mod virtio_blk;

pub use virtio_blk::*;

unsafe extern "Rust" {
    pub fn kern_miri_dma_map(ptr: *const u8, len: usize, direction: usize);
    pub fn kern_miri_dma_unmap(ptr: *const u8, len: usize);
}

/// The device reads.
pub const TO_DEVICE: usize = 0;
/// The device writes.
pub const FROM_DEVICE: usize = 1;
pub const BOTH: usize = 2;

/// `init_device`, and the page of the rings, the request header and the
/// status byte handed to the device.
pub unsafe fn init_mapped_device() {
    unsafe {
        init_device();
        kern_miri_dma_map(phys(RINGS), 0x1000, BOTH);
    }
}
