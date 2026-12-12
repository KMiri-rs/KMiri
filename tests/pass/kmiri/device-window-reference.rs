//@compile-flags: -Zkmiri-toml=dev/test_utils/acpi.toml -Zmiri-permissive-provenance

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
struct Version(u32);

/// The registers of the I/O APIC (`[ioapic]`, at 0xfec0_0000): the register
/// select, and the window onto the selected register.
#[repr(C)]
struct Registers {
    select: Volatile<u32>,
    _reserved: [u32; 3],
    window: Volatile<Version>,
}

fn main() {
    unsafe { prepare_paging() };
    let registers: &'static Registers = unsafe { &*at(LINEAR + 0xfec0_0000).cast() };
    registers.select.write(1);
    assert_eq!(registers.select.read(), 1);
    assert_eq!(registers.window.read().0, 0x0017_0020, "version 0x20, 24 pins");
    // The redirection entry of pin 3: masked at reset, then with a vector.
    registers.select.write(0x10 + 2 * 3);
    assert_eq!(registers.window.read().0, 1 << 16);
    registers.window.write(Version(0x30));
    assert_eq!(registers.window.read().0, 0x30, "the device took the write");
}
