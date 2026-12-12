//! What the `qemu-ref-*` tests share. Each of them makes the accesses that a
//! bare-metal guest makes on QEMU (`dev/qemu-reference`) and prints what it
//! reads in the same form, a line `name=<hex>` on standard error; the
//! expected output of the test is the output of that guest on QEMU.

#![allow(dead_code)]

use std::ptr::{read_volatile, write_volatile};
use std::sync::atomic::{AtomicUsize, Ordering};

unsafe extern "Rust" {
    fn kern_miri_port_read(port: u16, size: usize) -> u32;
    fn kern_miri_port_write(port: u16, size: usize, value: u32);
}

pub fn inb(port: u16) -> u8 {
    unsafe { kern_miri_port_read(port, 1) as u8 }
}

pub fn outb(port: u16, value: u8) {
    unsafe { kern_miri_port_write(port, 1, value.into()) }
}

pub fn inl(port: u16) -> u32 {
    unsafe { kern_miri_port_read(port, 4) }
}

pub fn outl(port: u16, value: u32) {
    unsafe { kern_miri_port_write(port, 4, value) }
}

#[path = "physical_copy.rs"]
mod physical_copy;

unsafe extern "Rust" {
    fn kern_miri_mmio_read(ptr: *const u8, size: usize) -> u64;
    fn kern_miri_mmio_write(ptr: *mut u8, size: usize, value: u64);
}

/// Where physical address 0 is: 0 on a machine without page tables, the
/// linear mapping after `map_devices`.
static LINEAR: AtomicUsize = AtomicUsize::new(0);

/// Maps physical memory, the devices' registers with it, for `rd32` and
/// `wr32`, on a machine with page tables. Without them the devices are at
/// their physical addresses.
pub fn map_devices() {
    unsafe { physical_copy::prepare_paging() }
    LINEAR.store(physical_copy::LINEAR, Ordering::Relaxed);
}

/// A load of `size` bytes at physical address `addr`: through the page tables
/// after `map_devices`, a volatile load where there are none.
fn load(addr: usize, size: usize) -> u64 {
    let linear = LINEAR.load(Ordering::Relaxed);
    unsafe {
        if linear != 0 {
            return kern_miri_mmio_read(physical_copy::at(linear + addr), size);
        }
        match size {
            1 => read_volatile(addr as *const u8).into(),
            2 => read_volatile(addr as *const u16).into(),
            _ => read_volatile(addr as *const u32).into(),
        }
    }
}

fn store(addr: usize, size: usize, value: u64) {
    let linear = LINEAR.load(Ordering::Relaxed);
    unsafe {
        if linear != 0 {
            return kern_miri_mmio_write(physical_copy::at(linear + addr), size, value);
        }
        match size {
            1 => write_volatile(addr as *mut u8, value as u8),
            2 => write_volatile(addr as *mut u16, value as u16),
            _ => write_volatile(addr as *mut u32, value as u32),
        }
    }
}

/// The 4 bytes at physical address `addr`.
pub fn rd32(addr: usize) -> u32 {
    load(addr, 4) as u32
}

pub fn wr32(addr: usize, value: u32) {
    store(addr, 4, value.into())
}

pub fn rd16(addr: usize) -> u16 {
    load(addr, 2) as u16
}

pub fn wr16(addr: usize, value: u16) {
    store(addr, 2, value.into())
}

pub fn rd8(addr: usize) -> u8 {
    load(addr, 1) as u8
}

pub fn wr8(addr: usize, value: u8) {
    store(addr, 1, value.into())
}

/// A plain load of a byte of memory at physical address `addr` (on a machine
/// without page tables); what it reads is not used.
pub fn touch(addr: usize) {
    let _byte = unsafe { std::ptr::with_exposed_provenance::<u8>(addr).read() };
}

/// The I/O APIC's register `reg`, through IOREGSEL and IOWIN.
pub fn ioapic_read(reg: u32) -> u32 {
    wr32(0xfec0_0000, reg);
    rd32(0xfec0_0010)
}

pub fn ioapic_write(reg: u32, value: u32) {
    wr32(0xfec0_0000, reg);
    wr32(0xfec0_0010, value);
}

/// I/O APIC pin `pin`: edge-triggered, unmasked, `vector`, to CPU 0.
pub fn ioapic_route(pin: u32, vector: u8) {
    ioapic_write(0x11 + 2 * pin, 0);
    ioapic_write(0x10 + 2 * pin, vector.into());
}

pub fn line(name: &str, value: u32) {
    eprintln!("{name}={value:x}");
}

/// The i8042: while its status (port 0x64) says "output buffer full", prints
/// the status and the byte (port 0x60), at most `max` bytes; then the status.
pub fn drain(name: &str, max: usize) {
    for _ in 0..max {
        let status = inb(0x64);
        if status & 1 == 0 {
            break;
        }
        line(&format!("{name}.status"), status.into());
        line(name, inb(0x60).into());
    }
    line(&format!("{name}.end"), inb(0x64).into());
}
