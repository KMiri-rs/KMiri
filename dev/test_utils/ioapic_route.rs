//! Routing a pin of the I/O APIC (`[ioapic]`, at its default address) to a
//! vector, through the window at `LINEAR` of the `physical_copy` fixture.

#![allow(dead_code)]

use super::utils::*;

/// The physical address of the I/O APIC's registers.
const IOAPIC: usize = 0xfec0_0000;

/// Unmasks I/O APIC pin `pin` as an edge-triggered interrupt with `vector`
/// for CPU 0.
pub fn ioapic_route(pin: u32, vector: u8) {
    let entry = 0x10 + 2 * pin;
    for (reg, value) in [(entry + 1, 0), (entry, u32::from(vector))] {
        unsafe {
            at(LINEAR + IOAPIC).cast::<u32>().write_volatile(reg.into());
            at(LINEAR + IOAPIC + 0x10).cast::<u32>().write_volatile(value.into());
        }
    }
}
