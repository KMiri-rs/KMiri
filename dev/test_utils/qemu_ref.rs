//! What the `qemu-ref-*` tests share. Each of them makes the accesses that a
//! bare-metal guest makes on QEMU (`dev/qemu-reference`) and prints what it
//! reads in the same form, a line `name=<hex>` on standard error; the
//! expected output of the test is the output of that guest on QEMU.

#![allow(dead_code)]

use std::sync::atomic::{AtomicUsize, Ordering};

#[path = "physical_copy.rs"]
mod physical_copy;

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

/// A load of `size` bytes at physical address `addr`: a volatile load,
/// through the page tables after `map_devices`.
fn load(addr: usize, size: usize) -> u64 {
    let linear = LINEAR.load(Ordering::Relaxed);
    unsafe { physical_copy::volatile_read(physical_copy::at(linear + addr), size) }
}

fn store(addr: usize, size: usize, value: u64) {
    let linear = LINEAR.load(Ordering::Relaxed);
    unsafe { physical_copy::volatile_write(physical_copy::at(linear + addr), size, value) }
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
