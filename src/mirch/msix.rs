//! MSI-X for a PCI function, as QEMU's `msix.c` has it (PCI Local Bus
//! Specification 3.0, section 6.8.2, and the PCI Express base specification):
//! the capability in the configuration space, the vector table and the pending
//! bit array in a BAR of the function, and the messages the function writes to
//! the local APIC of a CPU when it raises a vector.
//!
//! The capability is 12 bytes: the ID 0x11, the pointer to the next one, the
//! message control register (table size minus one in the low bits, "function
//! mask" in bit 14 and "enable" in bit 15, the last two writable) and the
//! locations of the table and the pending bit array, each a BAR index and an
//! offset. The table has one 16-byte entry for each vector: the message
//! address (low and high halves), the message data and the vector control
//! (bit 0 masks the vector). After reset all entries are masked. Table and
//! pending bit array accesses are 4 or 8 bytes wide, as on QEMU.
//!
//! A vector raised (`notify`) while it is masked, by its entry or by the
//! function mask, sets its pending bit instead. While MSI-X is disabled the
//! device does not call `notify`, as QEMU's `virtio_pci_notify` does not call
//! `msix_notify`. The message
//! goes out when the vector is unmasked: by writing the entry or the message
//! control register.
//!
//! The message must be one of the x86 form that KMiri's local APICs take: an
//! address in 0xfee00000..0xfeefffff (compatibility format, physical
//! destination mode, no redirection hint) and data with a fixed delivery mode
//! and edge trigger. The destination is the APIC ID in bits 12 to 19 of the
//! address (0xff for all CPUs) and the vector is the low byte of the data.
//! Anything else (a message with the remappable format, logical destination
//! mode, other delivery modes or level trigger) is reported.
//!
//! The function writes the message as DMA; it may do that only while its bus
//! master bit is set, and a vector raised otherwise is reported.

use super::pci::PciCapability;
use crate::*;

const CAP_ID_MSIX: u8 = 0x11;
const CAP_LEN: usize = 12;
const TABLE_OFFSET: u64 = 0;
const PBA_OFFSET: u64 = 0x800;
const ENTRY_SIZE: u64 = 16;
const CONTROL_ENABLE: u16 = 1 << 15;
const CONTROL_FUNCTION_MASK: u16 = 1 << 14;
const ENTRY_MASKED: u32 = 1;

/// A message to the local APIC of a CPU: the destination APIC ID and the vector.
#[derive(Clone, Copy, Debug)]
pub struct Msi {
    pub dest: u8,
    pub vector: u8,
}

pub struct Msix {
    bar: u8,
    /// Address low, address high, data and vector control of each entry.
    table: Vec<[u32; 4]>,
    pending: Vec<bool>,
    enabled: bool,
    function_mask: bool,
    outbox: Vec<Msi>,
}

impl Msix {
    /// MSI-X with `vectors` vectors, whose table and pending bit array are
    /// in BAR `bar`, at 0 and 0x800.
    pub fn new(bar: u8, vectors: usize) -> Self {
        assert!(vectors >= 1 && vectors as u64 * ENTRY_SIZE <= PBA_OFFSET);
        Msix {
            bar,
            table: vec![[0, 0, 0, ENTRY_MASKED]; vectors],
            pending: vec![false; vectors],
            enabled: false,
            function_mask: false,
            outbox: Vec::new(),
        }
    }

    /// The device reset: QEMU's `virtio_pci_reset` unuses all vectors, which
    /// clears their pending bits. The table is kept.
    pub fn reset(&mut self) {
        self.pending.fill(false);
    }

    pub fn vectors(&self) -> usize {
        self.table.len()
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// The capability, with the table and the pending bit array in the BAR.
    pub fn capability(&self) -> PciCapability {
        let mut bytes = vec![0u8; CAP_LEN];
        bytes[0] = CAP_ID_MSIX;
        bytes[2..4].copy_from_slice(&(self.table.len() as u16 - 1).to_le_bytes());
        bytes[4..8].copy_from_slice(&(TABLE_OFFSET as u32 | u32::from(self.bar)).to_le_bytes());
        bytes[8..12].copy_from_slice(&(PBA_OFFSET as u32 | u32::from(self.bar)).to_le_bytes());
        let mut writable = vec![0u8; CAP_LEN];
        writable[3] = ((CONTROL_ENABLE | CONTROL_FUNCTION_MASK) >> 8) as u8;
        PciCapability { bytes, writable, unmodelled: 0..0 }
    }

    /// The configuration space changed: the message control register may
    /// have too.
    pub fn config_written<'tcx>(&mut self, config: &[u8], bus_master: bool) -> InterpResult<'tcx> {
        let Some(cap) = find_capability(config, CAP_ID_MSIX) else { return interp_ok(()) };
        let control = u16::from_le_bytes([config[cap + 2], config[cap + 3]]);
        let was: Vec<bool> = (0..self.table.len()).map(|vector| self.masked(vector)).collect();
        self.enabled = control & CONTROL_ENABLE != 0;
        self.function_mask = control & CONTROL_FUNCTION_MASK != 0;
        self.unmasked(&was, bus_master)
    }

    /// Whether vector `vector` is masked.
    fn masked(&self, vector: usize) -> bool {
        !self.enabled || self.function_mask || self.table[vector][3] & ENTRY_MASKED != 0
    }

    /// Sends the message of each vector that is not masked now, was before
    /// (`was`) and has its pending bit set.
    fn unmasked<'tcx>(&mut self, was: &[bool], bus_master: bool) -> InterpResult<'tcx> {
        for vector in 0..self.table.len() {
            if was[vector] && !self.masked(vector) && self.pending[vector] {
                self.pending[vector] = false;
                self.send(vector, bus_master)?;
            }
        }
        interp_ok(())
    }

    /// The function raises `vector` (it has MSI-X enabled and the vector is
    /// one of its own): its message goes out, or its pending bit is set while
    /// it is masked.
    pub fn notify<'tcx>(&mut self, vector: usize, bus_master: bool) -> InterpResult<'tcx> {
        if self.masked(vector) {
            self.pending[vector] = true;
            return interp_ok(());
        }
        self.pending[vector] = false;
        self.send(vector, bus_master)
    }

    fn send<'tcx>(&mut self, vector: usize, bus_master: bool) -> InterpResult<'tcx> {
        let [low, high, data, _] = self.table[vector];
        let address = u64::from(high) << 32 | u64::from(low);
        if !bus_master {
            throw_unsup_format!(
                "MSI-X: the device would write the message of vector {vector} with the bus master bit of its command register clear, which KMiri does not model"
            );
        }
        let compatible = address >> 20 == 0xfee && address & 0xc == 0 && address & 0x10 == 0;
        if !compatible || data >> 8 != 0 {
            throw_unsup_format!(
                "MSI-X: the message of vector {vector} (address {address:#x}, data {data:#x}) is not the x86 compatibility format with a fixed delivery mode, physical destination and edge trigger"
            );
        }
        self.outbox.push(Msi { dest: (address >> 12) as u8, vector: data as u8 });
        interp_ok(())
    }

    /// The messages sent since the last call.
    pub fn take(&mut self) -> Vec<Msi> {
        std::mem::take(&mut self.outbox)
    }

    /// An access of `size` bytes at `offset` of the BAR with the table and
    /// the pending bit array.
    pub fn bar_access<'tcx>(
        &mut self,
        bus_master: bool,
        offset: u64,
        size: u64,
        value: Option<u64>,
    ) -> InterpResult<'tcx, u64> {
        // QEMU's MSI-X regions do not accept a misaligned access either.
        if size.is_power_of_two() && offset % size != 0 {
            throw_unsup_format!("MSI-X: a {size}-byte access at the unaligned offset {offset:#x} of the table or the pending bit array");
        }
        match size {
            4 => self.access4(bus_master, offset, value.map(|value| value as u32)).map(u64::from),
            8 => {
                let low = self.access4(bus_master, offset, value.map(|value| value as u32))?;
                let high = self.access4(bus_master, offset + 4, value.map(|value| (value >> 32) as u32))?;
                interp_ok(u64::from(low) | u64::from(high) << 32)
            }
            _ => throw_unsup_format!(
                "MSI-X: a {size}-byte access to the table or the pending bit array; QEMU takes 4 or 8 bytes"
            ),
        }
    }

    fn access4<'tcx>(
        &mut self,
        bus_master: bool,
        offset: u64,
        value: Option<u32>,
    ) -> InterpResult<'tcx, u32> {
        let table_end = TABLE_OFFSET + self.table.len() as u64 * ENTRY_SIZE;
        if (TABLE_OFFSET..table_end).contains(&offset) {
            let entry = ((offset - TABLE_OFFSET) / ENTRY_SIZE) as usize;
            let field = (offset % ENTRY_SIZE / 4) as usize;
            let Some(value) = value else { return interp_ok(self.table[entry][field]) };
            let was = self.masked(entry);
            self.table[entry][field] = value;
            if field == 3 && was && !self.masked(entry) && self.pending[entry] {
                self.pending[entry] = false;
                self.send(entry, bus_master)?;
            }
            return interp_ok(0);
        }
        let pba_end = PBA_OFFSET + (self.table.len() as u64).div_ceil(64) * 8;
        if (PBA_OFFSET..pba_end).contains(&offset) {
            // The pending bit array is read-only.
            let first = (offset - PBA_OFFSET) as usize / 4 * 32;
            return interp_ok(
                (0..32)
                    .filter(|bit| self.pending.get(first + bit).copied().unwrap_or(false))
                    .fold(0u32, |bits, bit| bits | 1 << bit),
            );
        }
        // Between the regions: nothing there.
        interp_ok(0)
    }
}

/// The offset of the capability with ID `id` in `config`, found by walking
/// the list from the capabilities pointer at 0x34.
pub fn find_capability(config: &[u8], id: u8) -> Option<usize> {
    let mut at = usize::from(config[0x34]);
    for _ in 0..48 {
        if at == 0 {
            return None;
        }
        if config[at] == id {
            return Some(at);
        }
        at = usize::from(config[at + 1]);
    }
    None
}

