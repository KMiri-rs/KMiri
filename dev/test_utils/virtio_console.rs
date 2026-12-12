//! Shared fixture for the `virtio-console` tests: a minimal driver for the
//! console of `virtio-console.toml` (virtio-mmio version 2), on top of the
//! `physical_copy` fixture. Queue 0 receives and queue 1 transmits; each has
//! 4 entries and its rings on an untyped page of its own.

#![allow(dead_code)]

#[path = "physical_copy.rs"]
mod physical_copy;

pub use physical_copy::*;

unsafe extern "Rust" {
    pub fn kern_miri_mmio_read(ptr: *const u8, size: usize) -> u64;
    pub fn kern_miri_mmio_write(ptr: *mut u8, size: usize, value: u64);
}

/// The physical address of the device's registers, as in `virtio-console.toml`.
pub const DEVICE: usize = 0x1000_8000;
pub const RECEIVEQ: usize = 0;
pub const TRANSMITQ: usize = 1;
pub const QUEUE_SIZE: usize = 4;
/// The buffers of the tests.
pub const BUFFERS: usize = DST;
pub const F_VERSION_1: u64 = 1 << 32;
pub const F_MULTIPORT: u64 = 1 << 1;
pub const F_EMERG_WRITE: u64 = 1 << 2;
/// The start of the configuration space.
pub const CONFIG: usize = 0x100;

/// The page with the rings of queue `queue`: the descriptor table, then the
/// available ring at 0x100 and the used ring at 0x200.
pub fn rings(queue: usize) -> usize {
    SRC + 0x1000 * queue
}

pub unsafe fn reg_read(offset: usize, size: usize) -> u32 {
    unsafe { kern_miri_mmio_read(at(LINEAR + DEVICE + offset), size) as u32 }
}

pub unsafe fn reg_write(offset: usize, size: usize, value: u32) {
    unsafe { kern_miri_mmio_write(at(LINEAR + DEVICE + offset), size, value.into()) }
}

/// Physical memory at `paddr` as a pointer to `T`, through `LINEAR`.
pub fn phys<T>(paddr: usize) -> *mut T {
    at(LINEAR + paddr).cast()
}

/// Sets up the paging, the pages of the rings and of the buffers, and the
/// device with the two queues of port 0 ready, following the driver
/// initialization of VIRTIO 1.3, 3.1.1, accepting `features`.
pub unsafe fn init_device(features: u64) {
    unsafe { init_device_queues(features, &[RECEIVEQ, TRANSMITQ]) }
}

/// `init_device` with the queues `queues` (numbers below 3) ready.
pub unsafe fn init_device_queues(features: u64, queues: &[usize]) {
    unsafe { init_queues(3, features, queues) }
}

/// `init_device_queues` for the device with virtio device ID `device`.
pub unsafe fn init_queues(device: u32, features: u64, queues: &[usize]) {
    unsafe {
        prepare_paging();
        kern_miri_alloc_pages(SRC, 3);
        kern_miri_alloc_pages(BUFFERS, 1);
        kern_miri_zero(BUFFERS, 1);
        reset_queues(device, features, queues);
    }
}

/// Resets the device, and sets it up again with empty rings.
pub unsafe fn reset_queues(device: u32, features: u64, queues: &[usize]) {
    unsafe {
        reg_write(0x070, 4, 0);
        kern_miri_zero(SRC, 3);
        assert_eq!(reg_read(0x000, 4), 0x7472_6976);
        assert_eq!(reg_read(0x004, 4), 2);
        assert_eq!(reg_read(0x008, 4), device, "the device ID");
        reg_write(0x070, 4, 0);
        reg_write(0x070, 4, 1);
        reg_write(0x070, 4, 1 | 2);
        reg_write(0x024, 4, 1);
        reg_write(0x020, 4, (features >> 32) as u32);
        reg_write(0x024, 4, 0);
        reg_write(0x020, 4, features as u32);
        reg_write(0x070, 4, 1 | 2 | 8);
        assert_eq!(reg_read(0x070, 4), 1 | 2 | 8, "FEATURES_OK");
        for &queue in queues {
            reg_write(0x030, 4, queue as u32);
            reg_write(0x038, 4, QUEUE_SIZE as u32);
            reg_write(0x080, 4, rings(queue) as u32);
            reg_write(0x090, 4, (rings(queue) + 0x100) as u32);
            reg_write(0x0a0, 4, (rings(queue) + 0x200) as u32);
            reg_write(0x044, 4, 1);
        }
        reg_write(0x070, 4, 1 | 2 | 8 | 4);
    }
}

/// Makes the buffer of `len` bytes at physical address `addr` available in
/// `queue` as descriptor `index`, device-writable or not, and notifies `notify`.
pub unsafe fn offer(
    queue: usize,
    index: usize,
    addr: usize,
    len: u32,
    writable: bool,
    notify: usize,
) {
    unsafe {
        let desc = rings(queue) + 16 * index;
        phys::<u64>(desc).write_volatile(addr as u64);
        phys::<u32>(desc + 8).write_volatile(len);
        phys::<u16>(desc + 12).write_volatile(if writable { 2 } else { 0 });
        phys::<u16>(desc + 14).write_volatile(0);
        let avail = rings(queue) + 0x100;
        let idx = phys::<u16>(avail + 2).read_volatile();
        phys::<u16>(avail + 4 + 2 * (idx as usize % QUEUE_SIZE)).write_volatile(index as u16);
        phys::<u16>(avail + 2).write_volatile(idx.wrapping_add(1));
        reg_write(0x050, 4, notify as u32);
    }
}

/// The index of the next entry the device will fill in the used ring of `queue`.
pub unsafe fn used_idx(queue: usize) -> u16 {
    unsafe { phys::<u16>(rings(queue) + 0x200 + 2).read_volatile() }
}

/// Entry `slot` of the used ring of `queue`: the chain's head and the bytes written.
pub unsafe fn used(queue: usize, slot: usize) -> (u32, u32) {
    unsafe {
        let elem = rings(queue) + 0x200 + 4 + 8 * slot;
        (phys::<u32>(elem).read_volatile(), phys::<u32>(elem + 4).read_volatile())
    }
}

/// Puts `bytes` at physical address `addr`.
pub unsafe fn put(addr: usize, bytes: &[u8]) {
    for (i, byte) in bytes.iter().enumerate() {
        unsafe { phys::<u8>(addr + i).write_volatile(*byte) };
    }
}

/// The `len` bytes at physical address `addr`.
pub unsafe fn get(addr: usize, len: usize) -> Vec<u8> {
    (0..len).map(|i| unsafe { phys::<u8>(addr + i).read_volatile() }).collect()
}
