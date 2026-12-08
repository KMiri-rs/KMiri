//! Shared fixture for the PCI tests: configuration space access by ports and
//! by the memory-mapped window, and a minimal driver for the modern virtio PCI
//! transport of the devices in `pci.toml` (queue 0 of 4 entries), on top of
//! the `physical_copy` fixture. The rings, and the request header and status
//! byte, are on untyped pages at `RINGS`.

#![allow(dead_code)]

#[path = "physical_copy.rs"]
mod physical_copy;

pub use physical_copy::*;

use std::sync::atomic::{AtomicBool, Ordering};

/// Whether the test has called `prepare_paging` through `paging`.
static PAGING: AtomicBool = AtomicBool::new(false);

/// `prepare_paging`, once.
pub unsafe fn paging() {
    unsafe {
        if !PAGING.swap(true, Ordering::SeqCst) {
            prepare_paging();
        }
    }
}

unsafe extern "Rust" {
    pub fn kern_miri_mmio_read(ptr: *const u8, size: usize) -> u64;
    pub fn kern_miri_mmio_write(ptr: *mut u8, size: usize, value: u64);
    pub fn kern_miri_port_read(port: u16, size: usize) -> u32;
    pub fn kern_miri_port_write(port: u16, size: usize, value: u32);
}

/// Where `pci.toml` puts the memory-mapped configuration space.
pub const ECAM: usize = 0xb000_0000;
pub const SLOT_HOST: u32 = 0;
pub const SLOT_RNG: u32 = 1;
pub const SLOT_BLK: u32 = 2;

pub const RINGS: usize = SRC;
pub const DESC: usize = RINGS;
pub const AVAIL: usize = RINGS + 0x100;
pub const USED: usize = RINGS + 0x200;
pub const HEADER: usize = RINGS + 0x300;
pub const STATUS: usize = RINGS + 0x310;
pub const QUEUE_SIZE: usize = 4;

/// The address register value for `offset` of function 0 of `slot` on bus 0.
pub fn config_address(slot: u32, offset: u32) -> u32 {
    0x8000_0000 | slot << 11 | offset & 0xfc
}

/// A read of `size` bytes of the configuration space through ports 0xcf8 and
/// 0xcfc.
pub unsafe fn port_read(slot: u32, offset: u32, size: usize) -> u32 {
    unsafe {
        kern_miri_port_write(0xcf8, 4, config_address(slot, offset));
        kern_miri_port_read(0xcfc + (offset & 3) as u16, size)
    }
}

pub unsafe fn port_write(slot: u32, offset: u32, size: usize, value: u32) {
    unsafe {
        kern_miri_port_write(0xcf8, 4, config_address(slot, offset));
        kern_miri_port_write(0xcfc + (offset & 3) as u16, size, value);
    }
}

pub fn ecam_address(bus: usize, slot: usize, function: usize, offset: usize) -> usize {
    ECAM + (bus << 20 | slot << 15 | function << 12 | offset)
}

/// A read of `size` bytes of the configuration space through the
/// memory-mapped window.
pub unsafe fn ecam_read(slot: usize, offset: usize, size: usize) -> u32 {
    unsafe { kern_miri_mmio_read(at(LINEAR + ecam_address(0, slot, 0, offset)), size) as u32 }
}

pub unsafe fn ecam_write(slot: usize, offset: usize, size: usize, value: u32) {
    unsafe { kern_miri_mmio_write(at(LINEAR + ecam_address(0, slot, 0, offset)), size, value.into()) }
}

/// Physical memory at `paddr` as a pointer to `T`, through `LINEAR`.
pub fn phys<T>(paddr: usize) -> *mut T {
    at(LINEAR + paddr).cast()
}

/// The address of BAR 4 of `slot`.
pub unsafe fn bar4(slot: usize) -> usize {
    unsafe { (ecam_read(slot, 0x10 + 4 * 4, 4) as usize & !0xf) | (ecam_read(slot, 0x10 + 5 * 4, 4) as usize) << 32 }
}

/// The offset of the virtio capability of type `cfg_type` in the
/// configuration space of `slot`, found by walking the capability list.
pub unsafe fn find_cap(slot: usize, cfg_type: u8) -> usize {
    unsafe {
        let mut at = ecam_read(slot, 0x34, 1) as usize;
        while at != 0 {
            if ecam_read(slot, at, 1) == 9 && ecam_read(slot, at + 3, 1) == cfg_type as u32 {
                return at;
            }
            at = ecam_read(slot, at + 1, 1) as usize;
        }
        panic!("no virtio capability of type {cfg_type}")
    }
}

pub const COMMON: usize = 0;
pub const ISR: usize = 0x1000;
pub const DEVICE_CFG: usize = 0x2000;
pub const NOTIFY: usize = 0x3000;

/// An access to the virtio region at `bar + offset`.
pub unsafe fn bar_read(bar: usize, offset: usize, size: usize) -> u64 {
    unsafe { kern_miri_mmio_read(at(LINEAR + bar + offset), size) }
}

pub unsafe fn bar_write(bar: usize, offset: usize, size: usize, value: u64) {
    unsafe { kern_miri_mmio_write(at(LINEAR + bar + offset), size, value) }
}

/// Sets up the paging (unless the test did) and the ring pages, turns on the bus master bit of
/// `slot` and brings its device up with queue 0 enabled, following the driver
/// initialization of VIRTIO 1.3, 3.1.1, accepting only `VIRTIO_F_VERSION_1`.
/// Returns the address of BAR 4.
pub unsafe fn init_device(slot: usize) -> usize {
    unsafe { init_device_accepting(slot, 1 << 32) }
}

/// `init_device`, with the driver accepting the features `accepted`.
pub unsafe fn init_device_accepting(slot: usize, accepted: u64) -> usize {
    unsafe {
        paging();
        kern_miri_alloc_pages(RINGS, 1);
        kern_miri_zero(RINGS, 1);
        let command = ecam_read(slot, 4, 2);
        ecam_write(slot, 4, 2, command | 4);
        let bar = bar4(slot);

        bar_write(bar, 0x14, 1, 0);
        bar_write(bar, 0x14, 1, 1 | 2);
        bar_write(bar, 0x08, 4, 1);
        bar_write(bar, 0x0c, 4, accepted >> 32);
        bar_write(bar, 0x08, 4, 0);
        bar_write(bar, 0x0c, 4, accepted & 0xffff_ffff);
        bar_write(bar, 0x14, 1, 1 | 2 | 8);
        assert_eq!(bar_read(bar, 0x14, 1), 1 | 2 | 8, "FEATURES_OK");
        bar_write(bar, 0x16, 2, 0);
        bar_write(bar, 0x18, 2, QUEUE_SIZE as u64);
        bar_write(bar, 0x20, 4, DESC as u64);
        bar_write(bar, 0x24, 4, 0);
        bar_write(bar, 0x28, 4, AVAIL as u64);
        bar_write(bar, 0x2c, 4, 0);
        bar_write(bar, 0x30, 4, USED as u64);
        bar_write(bar, 0x34, 4, 0);
        bar_write(bar, 0x1c, 2, 1);
        bar_write(bar, 0x14, 1, 1 | 2 | 8 | 4);
        bar
    }
}

unsafe fn set_desc(index: usize, addr: usize, len: u32, flags: u16, next: u16) {
    unsafe {
        let desc = DESC + 16 * index;
        phys::<u64>(desc).write_volatile(addr as u64);
        phys::<u32>(desc + 8).write_volatile(len);
        phys::<u16>(desc + 12).write_volatile(flags);
        phys::<u16>(desc + 14).write_volatile(next);
    }
}

unsafe fn publish(head: u16) {
    unsafe {
        let idx = phys::<u16>(AVAIL + 2).read_volatile();
        phys::<u16>(AVAIL + 4 + 2 * (idx as usize % QUEUE_SIZE)).write_volatile(head);
        phys::<u16>(AVAIL + 2).write_volatile(idx.wrapping_add(1));
    }
}

/// Notifies queue 0: a write to the notification area at offset 0.
pub unsafe fn notify(bar: usize) {
    unsafe { bar_write(bar, NOTIFY, 2, 0) }
}

/// Makes the device-writable buffer of `len` bytes at physical address `addr`
/// available as descriptor 0 and notifies queue 0, as for an entropy device.
pub unsafe fn rng_request(bar: usize, addr: usize, len: u32) {
    unsafe {
        set_desc(0, addr, len, 2, 0);
        publish(0);
        notify(bar);
    }
}

/// A block request of type `typ` (0 read, 1 write) for `sector` with a
/// 512-byte data buffer at physical address `data`; returns the status byte
/// once the request is in the used ring.
pub unsafe fn blk_request(bar: usize, typ: u32, sector: u64, data: usize) -> u8 {
    unsafe {
        phys::<u32>(HEADER).write_volatile(typ);
        phys::<u32>(HEADER + 4).write_volatile(0);
        phys::<u64>(HEADER + 8).write_volatile(sector);
        phys::<u8>(STATUS).write_volatile(0xff);
        let data_flags = if typ == 0 { 2 } else { 0 };
        set_desc(0, HEADER, 16, 1, 1);
        set_desc(1, data, 512, data_flags | 1, 2);
        set_desc(2, STATUS, 1, 2, 0);
        publish(0);
        notify(bar);
        phys::<u8>(STATUS).read_volatile()
    }
}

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
