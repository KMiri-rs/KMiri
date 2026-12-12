//! What the `qemu-ref-*` tests share. Each of them makes the accesses that a
//! bare-metal guest makes on QEMU (`dev/qemu-reference`) and prints what it
//! reads in the same form, a line `name=<hex>` on standard error; the
//! expected output of the test is the output of that guest on QEMU.

#![allow(dead_code)]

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

/// Maps physical memory, the devices' registers with it, for `rd32` and `wr32`.
pub fn map_devices() {
    unsafe { physical_copy::prepare_paging() }
}

/// The 4 bytes at physical address `addr`.
pub fn rd32(addr: usize) -> u32 {
    unsafe { kern_miri_mmio_read(physical_copy::at(physical_copy::LINEAR + addr), 4) as u32 }
}

pub fn wr32(addr: usize, value: u32) {
    unsafe {
        kern_miri_mmio_write(physical_copy::at(physical_copy::LINEAR + addr), 4, value.into())
    }
}

pub fn rd16(addr: usize) -> u16 {
    unsafe { kern_miri_mmio_read(physical_copy::at(physical_copy::LINEAR + addr), 2) as u16 }
}

pub fn wr16(addr: usize, value: u16) {
    unsafe {
        kern_miri_mmio_write(physical_copy::at(physical_copy::LINEAR + addr), 2, value.into())
    }
}

pub fn rd8(addr: usize) -> u8 {
    unsafe { kern_miri_mmio_read(physical_copy::at(physical_copy::LINEAR + addr), 1) as u8 }
}

pub fn wr8(addr: usize, value: u8) {
    unsafe {
        kern_miri_mmio_write(physical_copy::at(physical_copy::LINEAR + addr), 1, value.into())
    }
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
