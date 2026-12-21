//! Shared fixture for the `virtio-rng` tests: a minimal driver for the
//! entropy device of `virtio-rng.toml` (virtio-mmio version 2, queue 0 of 4
//! entries), on top of the `physical_copy` fixture. The rings are on untyped
//! pages at `RINGS`; each test chooses where the buffers are.

#![allow(dead_code)]

#[path = "physical_copy.rs"]
mod physical_copy;

pub use physical_copy::*;

/// The physical address of the device's registers, as in `virtio-rng.toml`.
pub const DEVICE: usize = 0x1000_8000;
/// Its interrupt line.
pub const LINE: u32 = 8;
pub const RINGS: usize = SRC;
pub const DESC: usize = RINGS;
pub const AVAIL: usize = RINGS + 0x100;
pub const USED: usize = RINGS + 0x200;
pub const QUEUE_SIZE: usize = 4;

pub unsafe fn reg_read(offset: usize) -> u32 {
    unsafe { at(LINEAR + DEVICE + offset).cast::<u32>().read_volatile() }
}

pub unsafe fn reg_write(offset: usize, value: u32) {
    unsafe { at(LINEAR + DEVICE + offset).cast::<u32>().write_volatile(value.into()) }
}

/// Physical memory at `paddr` as a pointer to `T`, through `LINEAR`.
pub fn phys<T>(paddr: usize) -> *mut T {
    at(LINEAR + paddr).cast()
}

/// Sets up the paging, the ring pages, and the device with queue 0 ready,
/// following the driver initialization of VIRTIO 1.3, 3.1.1, accepting only
/// `VIRTIO_F_VERSION_1`.
pub unsafe fn init_device() {
    unsafe { init_device_accepting(1 << 32) }
}

/// `init_device`, with the driver accepting the features `accepted`.
pub unsafe fn init_device_accepting(accepted: u64) {
    unsafe { init_device_with(accepted, RINGS) }
}

/// `init_device_accepting`, with the rings handed to the device at device
/// address `rings`.
pub unsafe fn init_device_with(accepted: u64, rings: usize) {
    unsafe {
        prepare_paging();
        kern_miri_alloc_pages(RINGS, 1);
        zero_frames(RINGS, 1);
        kern_miri_dma_map(rings, phys(RINGS), 0x1000, 2);

        assert_eq!(reg_read(0x000), 0x7472_6976);
        assert_eq!(reg_read(0x004), 2);
        assert_eq!(reg_read(0x008), 4, "entropy device");
        reg_write(0x070, 0);
        reg_write(0x070, 1 | 2);
        reg_write(0x024, 1);
        reg_write(0x020, (accepted >> 32) as u32);
        reg_write(0x024, 0);
        reg_write(0x020, accepted as u32);
        reg_write(0x070, 1 | 2 | 8);
        assert_eq!(reg_read(0x070), 1 | 2 | 8, "FEATURES_OK");
        reg_write(0x030, 0);
        reg_write(0x038, QUEUE_SIZE as u32);
        for (register, ring) in [(0x080, DESC), (0x090, AVAIL), (0x0a0, USED)] {
            let ring = rings + (ring - RINGS);
            reg_write(register, ring as u32);
            reg_write(register + 4, (ring >> 32) as u32);
        }
        reg_write(0x044, 1);
        reg_write(0x070, 1 | 2 | 8 | 4);
    }
}

/// Makes the device-writable buffer of `len` bytes at device address
/// `addr` available as descriptor `index`, and notifies queue 0.
pub unsafe fn request(index: usize, addr: usize, len: u32) {
    unsafe {
        let desc = DESC + 16 * index;
        phys::<u64>(desc).write_volatile(addr as u64);
        phys::<u32>(desc + 8).write_volatile(len);
        phys::<u16>(desc + 12).write_volatile(2);
        phys::<u16>(desc + 14).write_volatile(0);
        let idx = phys::<u16>(AVAIL + 2).read_volatile();
        phys::<u16>(AVAIL + 4 + 2 * (idx as usize % QUEUE_SIZE)).write_volatile(index as u16);
        phys::<u16>(AVAIL + 2).write_volatile(idx.wrapping_add(1));
        reg_write(0x050, 0);
    }
}

/// The index of the next entry the device will fill in the used ring.
pub unsafe fn used_idx() -> u16 {
    unsafe { phys::<u16>(USED + 2).read_volatile() }
}

/// Entry `slot` of the used ring: the chain's head and the bytes written.
pub unsafe fn used(slot: usize) -> (u32, u32) {
    unsafe {
        let elem = USED + 4 + 8 * slot;
        (phys::<u32>(elem).read_volatile(), phys::<u32>(elem + 4).read_volatile())
    }
}
