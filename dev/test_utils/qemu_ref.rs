//! What the `qemu-ref-*` tests share. Each of them makes the accesses that a
//! bare-metal guest makes on QEMU (`dev/qemu-reference`) and prints what it
//! reads in the same form, a line `name=<hex>` on standard error; the
//! expected output of the test is the output of that guest on QEMU.

#![allow(dead_code)]

#[path = "physical_copy.rs"]
mod physical_copy;

/// A volatile load of `size` bytes at physical address `addr`, on a machine
/// without page tables.
fn load(addr: usize, size: usize) -> u64 {
    unsafe { physical_copy::volatile_read(physical_copy::at(addr), size) }
}

fn store(addr: usize, size: usize, value: u64) {
    unsafe { physical_copy::volatile_write(physical_copy::at(addr), size, value) }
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

pub fn line(name: &str, value: u32) {
    eprintln!("{name}={value:x}");
}
