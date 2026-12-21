//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-net.toml -Zmiri-permissive-provenance

//! A kernel may make a reference to the registers of a device (`&Registers`
//! at the address of the device's window), as register crates do, and reach
//! each register with a volatile access through it. The register window is
//! memory that exists, so the reference is valid; its bytes are the device's,
//! which only volatile accesses reach.
//!
//! A register type that wraps an integer (as `volatile::Volatile<u32>` does)
//! is that integer to the device.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use std::cell::UnsafeCell;
use std::ptr::{read_volatile, write_volatile};

use utils::*;

/// A register, as the `volatile` crate has it.
#[repr(transparent)]
struct Volatile<T>(UnsafeCell<T>);

impl<T: Copy> Volatile<T> {
    fn read(&self) -> T {
        unsafe { read_volatile(self.0.get()) }
    }

    fn write(&self, value: T) {
        unsafe { write_volatile(self.0.get(), value) }
    }
}

/// A register type of the kernel's own that holds an integer.
#[derive(Clone, Copy)]
#[repr(transparent)]
struct Status(u32);

/// The registers of a virtio-mmio device, up to its status.
#[repr(C)]
struct Registers {
    magic: Volatile<u32>,
    _reserved: [u32; 27],
    status: Volatile<Status>,
}

fn main() {
    unsafe { prepare_paging() };
    let registers: &'static Registers = unsafe { &*at(LINEAR + 0x1000_8000).cast() };
    assert_eq!(registers.magic.read(), u32::from_le_bytes(*b"virt"));
    assert_eq!(registers.status.read().0, 0);
    registers.status.write(Status(1));
    assert_eq!(registers.status.read().0, 1, "the device took the write");
}
