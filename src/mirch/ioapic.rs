//! An I/O APIC at the address that `[ioapic]` in the KMiri config gives, on the
//! device bus (`bus.rs`), as QEMU's `hw/intc/ioapic.c` (version 0x20, 24 pins)
//! models one.
//!
//! The I/O APIC takes the interrupt lines of devices: pin `n` is the device
//! line numbered `n` in the config (a global system interrupt, GSI, when the
//! I/O APIC's GSI base is 0). Each pin has a 64-bit redirection table entry
//! (RTE) that says which vector to send to which CPU. The registers are
//! reached through a window of two: a write to `IOREGSEL` (offset 0x00) picks
//! the register that 4-byte accesses to `IOWIN` (offset 0x10) then read or
//! write: 0x00 the ID, 0x01 the version (0x20, and the highest pin, 23, in
//! bits 16..24), 0x02 the arbitration ID, and `0x10 + 2n` / `0x11 + 2n` the low
//! and high halves of the RTE of pin `n`. Other offsets in the 4 KiB window
//! read 0 and ignore writes, and so do `IOWIN` accesses of other sizes, as on
//! QEMU. All RTEs start masked.
//!
//! An edge-triggered pin delivers one interrupt each time its device asserts
//! the line (`Device::irq_lines`), whether or not the line was already high:
//! QEMU sends a message for every `qemu_set_irq(line, 1)` of the device.
//! Assertions while the pin is masked are dropped, as the 82093AA manual says
//! and QEMU does. The message goes to the local APIC of the CPU whose ID is
//! the RTE's destination (physical destination mode; 0xff is every CPU); a
//! destination that is no CPU drops it, as on QEMU. A local APIC holds one
//! request per vector until the CPU takes it, so a message for a vector that
//! is already pending on that CPU merges with it.
//!
//! Not modelled, and reported when the kernel would make them matter by
//! unmasking an RTE that uses them: level-triggered pins (they need the remote
//! IRR and the local APIC's end-of-interrupt broadcast, and KMiri has no
//! local APIC registers), logical destination mode, delivery modes other than
//! fixed and lowest priority (SMI, NMI, INIT, ExtINT), and the remappable
//! format of interrupt remapping (bit 48), which needs an IOMMU.

use rustc_data_structures::fx::FxHashMap;
use serde::Deserialize;

use super::bus::{Device, DeviceAccess};
use crate::*;

/// `[ioapic]` in the KMiri config.
#[derive(Clone, Debug, Deserialize)]
pub struct IoApicConfigToml {
    /// Physical address of the register window (QEMU's `IO_APIC_DEFAULT_ADDRESS`).
    #[serde(default = "default_base_addr")]
    pub base_addr: u64,
    /// The I/O APIC ID, bits 24..28 of the ID register.
    #[serde(default)]
    pub id: u8,
}

fn default_base_addr() -> u64 {
    0xfec0_0000
}

/// The size of the register window.
pub const IOAPIC_WINDOW: u64 = 0x1000;
/// The number of pins.
pub const IOAPIC_NUM_PINS: u32 = 24;

const IOREGSEL: u64 = 0x00;
const IOWIN: u64 = 0x10;
const EOI: u64 = 0x40;
const REG_ID: u8 = 0x00;
const REG_VER: u8 = 0x01;
const REG_ARB: u8 = 0x02;
const REG_REDTBL_BASE: u8 = 0x10;
const VERSION: u32 = 0x20;

const RTE_MASKED: u64 = 1 << 16;
const RTE_TRIGGER_LEVEL: u64 = 1 << 15;
const RTE_REMOTE_IRR: u64 = 1 << 14;
const RTE_DELIVERY_STATUS: u64 = 1 << 12;
const RTE_DEST_LOGICAL: u64 = 1 << 11;
const RTE_REMAPPABLE: u64 = 1 << 48;
const RTE_RO_BITS: u64 = RTE_REMOTE_IRR | RTE_DELIVERY_STATUS;
const DM_FIXED: u64 = 0;
const DM_LOWEST_PRIORITY: u64 = 1;

pub struct IoApic {
    base_addr: u64,
    id: u8,
    ioregsel: u8,
    rte: [u64; IOAPIC_NUM_PINS as usize],
    /// The assertions of each line of each device (by the device's index in
    /// `MiriMachine::devices`) that the I/O APIC has seen.
    seen_asserts: FxHashMap<(usize, u32), u64>,
}

impl IoApic {
    pub fn new(config: &IoApicConfigToml) -> Self {
        Self {
            base_addr: config.base_addr,
            id: config.id & 0xf,
            ioregsel: 0,
            rte: [RTE_MASKED; IOAPIC_NUM_PINS as usize],
            seen_asserts: FxHashMap::default(),
        }
    }

    fn read_iowin(&self) -> u32 {
        match self.ioregsel {
            REG_ID | REG_ARB => u32::from(self.id) << 24,
            REG_VER => VERSION | ((IOAPIC_NUM_PINS - 1) << 16),
            sel => match self.rte_index(sel) {
                Some(pin) if sel & 1 == 1 => (self.rte[pin] >> 32) as u32,
                Some(pin) => self.rte[pin] as u32,
                None => 0,
            },
        }
    }

    fn rte_index(&self, sel: u8) -> Option<usize> {
        let index = usize::from(sel.checked_sub(REG_REDTBL_BASE)? >> 1);
        (index < IOAPIC_NUM_PINS as usize).then_some(index)
    }

    fn write_iowin<'tcx>(&mut self, value: u32) -> InterpResult<'tcx> {
        match self.ioregsel {
            REG_ID => self.id = ((value >> 24) & 0xf) as u8,
            REG_VER | REG_ARB => {}
            sel => {
                let Some(pin) = self.rte_index(sel) else { return interp_ok(()) };
                let ro_bits = self.rte[pin] & RTE_RO_BITS;
                let mut rte = if sel & 1 == 1 {
                    (self.rte[pin] & 0xffff_ffff) | (u64::from(value) << 32)
                } else {
                    (self.rte[pin] & !0xffff_ffff) | u64::from(value)
                };
                rte = (rte & !RTE_RO_BITS) | ro_bits;
                if rte & RTE_TRIGGER_LEVEL == 0 {
                    rte &= !RTE_REMOTE_IRR;
                }
                self.rte[pin] = rte;
                self.check_unmasked(pin)?;
            }
        }
        interp_ok(())
    }

    /// Reports an unmasked RTE that asks for something KMiri does not model.
    fn check_unmasked<'tcx>(&self, pin: usize) -> InterpResult<'tcx> {
        let rte = self.rte[pin];
        if rte & RTE_MASKED != 0 {
            return interp_ok(());
        }
        let what = if rte & RTE_REMAPPABLE != 0 {
            "is in the remappable format of interrupt remapping, which needs an IOMMU"
        } else if rte & RTE_TRIGGER_LEVEL != 0 {
            "is level-triggered, which needs the local APIC's end-of-interrupt broadcast"
        } else if rte & RTE_DEST_LOGICAL != 0 {
            "uses logical destination mode"
        } else if !matches!((rte >> 8) & 7, DM_FIXED | DM_LOWEST_PRIORITY) {
            "uses a delivery mode other than fixed and lowest priority"
        } else {
            return interp_ok(());
        };
        throw_unsup_format!(
            "I/O APIC at {:#x}: pin {pin} is unmasked with RTE {rte:#018x}, which {what}; KMiri does not model that",
            self.base_addr
        )
    }

    /// Takes the assertions that the devices made since the last call: each
    /// `(device index, line, assertions so far)`. Returns the messages to send,
    /// as `(destination APIC ID, vector, pin)`.
    pub fn take_assertions(&mut self, lines: &[(usize, u32, u64)]) -> Vec<(u8, u8, u32)> {
        let mut messages = Vec::new();
        for &(device, line, asserts) in lines {
            let seen = self.seen_asserts.entry((device, line)).or_default();
            let new = asserts.saturating_sub(*seen);
            *seen = asserts;
            let Some(&rte) = self.rte.get(line as usize) else { continue };
            if new == 0 || rte & RTE_MASKED != 0 {
                continue;
            }
            // Edge-triggered (`check_unmasked` let nothing else be unmasked).
            // Several assertions in a row merge in the local APIC.
            messages.push(((rte >> 56) as u8, rte as u8, line));
        }
        messages
    }
}

impl Device for IoApic {
    fn window(&self) -> (u64, u64) {
        (self.base_addr, IOAPIC_WINDOW)
    }

    fn access<'tcx>(
        &mut self,
        _this: &mut MiriInterpCx<'tcx>,
        access: &DeviceAccess<'tcx>,
        value: Option<u64>,
    ) -> InterpResult<'tcx, u64> {
        let (addr, size) = (access.paddr, access.size);
        if addr < self.base_addr || access.end() > self.base_addr + IOAPIC_WINDOW {
            throw_unsup_format!(
                "I/O APIC at {:#x}: a {size}-byte access at {addr:#x} crosses the edge of its window",
                self.base_addr
            );
        }
        if let Some(ty) = access.ty
            && !ty.is_integral()
        {
            throw_unsup_format!(
                "I/O APIC at {:#x}: a volatile access of type `{ty}` at {addr:#x}; only integer accesses are modelled",
                self.base_addr
            );
        }
        // QEMU decodes only the low byte of the offset.
        let offset = (addr - self.base_addr) & 0xff;
        match value {
            None =>
                interp_ok(u64::from(match offset {
                    IOREGSEL => u32::from(self.ioregsel),
                    IOWIN if size == 4 => self.read_iowin(),
                    _ => 0,
                })),
            Some(value) => {
                match offset {
                    IOREGSEL => self.ioregsel = value as u8,
                    IOWIN if size == 4 => self.write_iowin(value as u32)?,
                    // The explicit EOI of version 0x20 clears the remote IRR of
                    // level-triggered pins, which are not modelled.
                    EOI => {}
                    _ => {}
                }
                interp_ok(0)
            }
        }
    }
}
