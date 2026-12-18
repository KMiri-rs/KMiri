//! A PCI host bridge and bus 0, as QEMU's `q35` machine has them
//! (`hw/pci-host/q35.c`, `hw/pci/pci.c`), on the device bus (`bus.rs`). The
//! `[pci]` entry of the KMiri config adds them, and the entries of the
//! devices (`[[virtio_rng_pci]]`, `[[virtio_blk_pci]]`) name the slots the
//! functions occupy.
//!
//! The configuration space is reached the two ways a kernel reaches it on a
//! PC:
//!
//! - through the memory-mapped window (ECAM, "MMCFG"): 4 KiB for each function
//!   from `ecam_base` (QEMU's default 0xb0000000), 1 MiB for each of the
//!   `buses` buses (QEMU's q35 has 256, 256 MiB; KMiri's default is 1, see
//!   `PciConfigToml::buses`). The ACPI tables (`acpi.rs`) describe it in an
//!   MCFG table. Accesses are 1, 2 or 4 bytes; past the window the bus floats.
//! - through I/O ports 0xcf8 (the address register, accessed whole or in
//!   parts) and 0xcfc to 0xcff (the data port, 1, 2 or 4 bytes), with the enable bit 31 of the
//!   address set; with it clear, the data port reads as all ones.
//!
//! Slot 0 holds QEMU's host bridge (Intel 82G33, 8086:29c0). A function that
//! is not there, any bus other than 0 and an offset of 256 or more (no
//! extended configuration space) read as all ones, and writes to them are
//! dropped, as on QEMU.
//!
//! Each function has the type 0 header that QEMU gives a PCI device: the
//! registers that QEMU makes read-only are, the command register has the bits
//! of QEMU's write mask, and the base address registers (BARs) have the
//! behavior that the PCI specification describes and QEMU's `pci_update_mappings`
//! implements:
//!
//! - A BAR's size is a power of two. Writing all ones and reading the register
//!   back gives the size (the address bits below it read 0), so that a kernel
//!   can size it. A 64-bit BAR takes two registers.
//! - The machine acts as the firmware does before the kernel starts: it gives
//!   each BAR an address, in the order of the slots and of the BARs, from
//!   `mem32_base` (QEMU `q35`'s PCI hole: 0xfebd0000) for 32-bit BARs or
//!   `mem64_base` (0xfe000000) for 64-bit prefetchable ones, aligned to the
//!   BAR's size, and sets the memory space bit of the command register. The
//!   addresses are those of OVMF/SeaBIOS only by the pattern, not by value.
//! - A BAR is in the address space while the memory space bit is set and its
//!   address is not 0 (and ends below 4 GiB for a 32-bit one). An access to
//!   the window of a BAR that is in the address space goes to the function.
//!   Elsewhere the bus floats.
//!
//! A function's MSI-X is in `msix.rs`.
//!
//! Not modelled: bridges and buses other than 0, I/O BARs, the expansion
//! ROM BAR, INTx interrupt routing, PCIe capabilities and extended
//! configuration space, the host bridge's PCIEXBAR and other registers, the
//! status register's error bits, and the rest of q35's southbridge. Writes to
//! a capability's bytes that the function does not model are reported.

use serde::Deserialize;

use super::bus::{Device, DeviceAccess};
use super::msix::Msi;
use crate::*;

/// `[pci]` in the KMiri config.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PciConfigToml {
    /// Where the memory-mapped configuration space starts (QEMU's
    /// `MCH_HOST_BRIDGE_PCIEXBAR_DEFAULT`).
    #[serde(default = "default_ecam_base")]
    pub ecam_base: u64,
    /// How many buses, from bus 0, the memory-mapped configuration space and
    /// the MCFG table cover: 1 to 256, 1 MiB each. QEMU's q35 has 256
    /// (`buses = 256` gives its layout); the default is 1. The modelled
    /// devices are all on bus 0 and there are no bridges, so a kernel finds the
    /// same devices either way: what changes is the size of the window, which a
    /// kernel such as Asterinas maps whole, taking tens of minutes for 256 MiB
    /// under the interpreter.
    #[serde(default = "default_buses")]
    pub buses: u16,
    /// Where the BARs of 32-bit memory are assigned from.
    #[serde(default = "default_mem32_base")]
    pub mem32_base: u64,
    /// Where the BARs of 64-bit prefetchable memory are assigned from.
    #[serde(default = "default_mem64_base")]
    pub mem64_base: u64,
}

fn default_ecam_base() -> u64 {
    0xb000_0000
}
fn default_buses() -> u16 {
    1
}
fn default_mem32_base() -> u64 {
    0xfebd_0000
}
fn default_mem64_base() -> u64 {
    0xfe00_0000
}

/// The memory-mapped configuration space of one bus.
pub const PCI_ECAM_BUS_SIZE: u64 = 0x10_0000;
/// The most buses `[pci]` can have.
pub const PCI_MAX_BUSES: u16 = 256;

impl PciConfigToml {
    /// The size of the memory-mapped configuration space.
    pub fn ecam_size(&self) -> u64 {
        u64::from(self.buses) * PCI_ECAM_BUS_SIZE
    }
}
const CONFIG_SIZE: usize = 256;
/// What the BARs of one device take from the 32-bit and from the 64-bit pool
/// at most; `[pci]` is checked against the other windows with these.
pub const PCI_MEM32_PER_DEVICE: u64 = 0x1000;
pub const PCI_MEM64_PER_DEVICE: u64 = 0x4000;

const PORT_ADDRESS: u16 = 0xcf8;
const PORT_DATA: u16 = 0xcfc;

/// Class codes (base class and subclass, then the programming interface 0).
pub const PCI_CLASS_HOST_BRIDGE: u32 = 0x06_00_00;

const REG_COMMAND: usize = 0x04;
const REG_STATUS: usize = 0x06;
const REG_CAPABILITIES: usize = 0x34;
const REG_BAR0: usize = 0x10;
const STATUS_CAPABILITY_LIST: u16 = 1 << 4;
const COMMAND_MEMORY: u16 = 1 << 1;
pub const COMMAND_BUS_MASTER: u16 = 1 << 2;
/// QEMU's write mask of the command register (`pci_init_wmask`): I/O, memory,
/// bus master, SERR, INTx disable.
const COMMAND_WRITABLE: u16 = 0x0507;
/// Where QEMU puts the first capability: it takes the first free bytes after
/// the header.
const FIRST_CAPABILITY: usize = 0x40;

/// The kind of a BAR.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarKind {
    /// 32-bit memory, not prefetchable.
    Mem32,
    /// 64-bit memory, prefetchable.
    Mem64Prefetchable,
}

/// A BAR a function has: register `index` (a 64-bit one also takes
/// `index + 1`) of `size` bytes, a power of two of at least 16.
#[derive(Clone, Copy, Debug)]
pub struct BarSpec {
    pub index: u8,
    pub size: u64,
    pub kind: BarKind,
}

/// What identifies a function.
pub struct PciIds {
    pub vendor: u16,
    pub device: u16,
    pub revision: u8,
    /// The class code: base class, subclass and programming interface.
    pub class: u32,
    pub subsystem_vendor: u16,
    pub subsystem: u16,
    /// 1 to 4 for INTA to INTD, 0 for none.
    pub interrupt_pin: u8,
}

/// A capability in the capability list: its bytes, from the ID to the end,
/// the bits of them the driver can write, and the range of its bytes (counted
/// from its start) that the function does not model, which a write must not
/// touch. The byte after the ID (the pointer to the next capability) is the
/// host's.
pub struct PciCapability {
    pub bytes: Vec<u8>,
    pub writable: Vec<u8>,
    pub unmodelled: std::ops::Range<usize>,
}

/// A function of a PCI device: what its configuration space says it is, and
/// what its BARs do.
pub trait PciFunction {
    fn ids(&self) -> PciIds;
    fn bars(&self) -> Vec<BarSpec>;
    /// The capabilities, in the order the device adds them. QEMU links each
    /// one in at the head of the list, and puts it in the first free bytes
    /// after the previous one.
    fn capabilities(&self) -> Vec<PciCapability> {
        Vec::new()
    }
    /// A load (if `value` is `None`) or a store of `size` bytes (1, 2 or 4) at
    /// `offset` of BAR `bar`, in the address space. `bus_master` is the
    /// command register's bus master bit: the function may use DMA only while
    /// it is set.
    fn bar_access<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        bus_master: bool,
        bar: u8,
        offset: u64,
        size: u64,
        value: Option<u64>,
    ) -> InterpResult<'tcx, u64>;
    /// The configuration space has been written: `config` is the new content
    /// of the 256 bytes, with the capabilities (MSI-X control) the host
    /// keeps for the function. `bus_master` is the command register's bus
    /// master bit.
    fn config_written<'tcx>(&mut self, _config: &[u8], _bus_master: bool) -> InterpResult<'tcx> {
        interp_ok(())
    }
    /// The messages the function has sent to the local APICs since the last
    /// call: the destination APIC ID and the vector.
    fn take_msis(&mut self) -> Vec<Msi> {
        Vec::new()
    }
    /// The time at which the function next changes by itself.
    fn next_event(&self) -> Option<u64> {
        None
    }
    /// Brings the function up to time `now`.
    fn advance<'tcx>(
        &mut self,
        _this: &mut MiriInterpCx<'tcx>,
        _bus_master: bool,
        _now: u64,
    ) -> InterpResult<'tcx> {
        interp_ok(())
    }
}

/// The host bridge: a function with no BARs.
struct HostBridge;

impl PciFunction for HostBridge {
    fn ids(&self) -> PciIds {
        PciIds {
            vendor: 0x8086,
            device: 0x29c0,
            revision: 0,
            class: PCI_CLASS_HOST_BRIDGE,
            subsystem_vendor: 0x1af4,
            subsystem: 0x1100,
            interrupt_pin: 0,
        }
    }
    fn bars(&self) -> Vec<BarSpec> {
        Vec::new()
    }
    fn bar_access<'tcx>(
        &mut self,
        _this: &mut MiriInterpCx<'tcx>,
        _bus_master: bool,
        _bar: u8,
        _offset: u64,
        _size: u64,
        _value: Option<u64>,
    ) -> InterpResult<'tcx, u64> {
        unreachable!("the host bridge has no BARs")
    }
}

struct PciDevice {
    slot: u8,
    function: Box<dyn PciFunction>,
    config: [u8; CONFIG_SIZE],
    /// The bits of `config` that a write changes.
    writable: [u8; CONFIG_SIZE],
    /// Ranges of `config` that a write must not touch (`PciCapability`).
    unmodelled: Vec<std::ops::Range<usize>>,
    bars: Vec<BarSpec>,
    /// The address of each BAR (`bars`), with the bits below its size clear.
    bar_addr: Vec<u64>,
}

impl PciDevice {
    fn new(slot: u8, function: Box<dyn PciFunction>) -> Self {
        let ids = function.ids();
        let mut config = [0u8; CONFIG_SIZE];
        let mut writable = [0u8; CONFIG_SIZE];
        let put16 = |config: &mut [u8; CONFIG_SIZE], at: usize, value: u16| {
            config[at..at + 2].copy_from_slice(&value.to_le_bytes())
        };
        put16(&mut config, 0x00, ids.vendor);
        put16(&mut config, 0x02, ids.device);
        config[0x08] = ids.revision;
        config[0x09..0x0c].copy_from_slice(&ids.class.to_le_bytes()[..3]);
        put16(&mut config, 0x2c, ids.subsystem_vendor);
        put16(&mut config, 0x2e, ids.subsystem);
        config[0x3d] = ids.interrupt_pin;
        // Cache line size and interrupt line are the registers QEMU makes
        // writable besides the command register and the BARs.
        writable[0x0c] = 0xff;
        writable[0x3c] = 0xff;
        writable[REG_COMMAND..REG_COMMAND + 2].copy_from_slice(&COMMAND_WRITABLE.to_le_bytes());

        let mut unmodelled = Vec::new();
        let mut next_free = FIRST_CAPABILITY;
        let mut head = 0u8;
        for capability in function.capabilities() {
            let at = next_free;
            let len = capability.bytes.len();
            assert!(at + len <= CONFIG_SIZE, "capabilities do not fit in the configuration space");
            config[at..at + len].copy_from_slice(&capability.bytes);
            writable[at..at + len].copy_from_slice(&capability.writable);
            config[at + 1] = head;
            unmodelled.push(at + capability.unmodelled.start..at + capability.unmodelled.end);
            head = at as u8;
            next_free = (at + len).next_multiple_of(4);
        }
        if head != 0 {
            config[REG_CAPABILITIES] = head;
            put16(&mut config, REG_STATUS, STATUS_CAPABILITY_LIST);
        }
        let bars = function.bars();
        PciDevice { slot, function, config, writable, unmodelled, bar_addr: vec![0; bars.len()], bars }
    }

    fn command(&self) -> u16 {
        u16::from_le_bytes([self.config[REG_COMMAND], self.config[REG_COMMAND + 1]])
    }

    fn bus_master(&self) -> bool {
        self.command() & COMMAND_BUS_MASTER != 0
    }

    /// The bits of the low register of BAR `bar` that hold its address.
    fn low_mask(spec: &BarSpec) -> u32 {
        (!(spec.size - 1) as u32) & 0xffff_fff0
    }

    /// The value of the 4 bytes of BAR register `reg` (0 to 5).
    fn bar_register(&self, reg: usize) -> u32 {
        for (spec, &addr) in self.bars.iter().zip(&self.bar_addr) {
            let low = usize::from(spec.index);
            if reg == low {
                let flags = match spec.kind {
                    BarKind::Mem32 => 0,
                    BarKind::Mem64Prefetchable => 0xc,
                };
                return (addr as u32 & Self::low_mask(spec)) | flags;
            }
            if spec.kind == BarKind::Mem64Prefetchable && reg == low + 1 {
                return (addr >> 32) as u32;
            }
        }
        0
    }

    /// Stores `value` to BAR register `reg`; the bits that are not address
    /// bits of the BAR's size stay clear.
    fn set_bar_register(&mut self, reg: usize, value: u32) {
        for (spec, addr) in self.bars.iter().zip(&mut self.bar_addr) {
            let low = usize::from(spec.index);
            if reg == low {
                *addr = (*addr & !0xffff_ffff) | u64::from(value & Self::low_mask(spec));
            } else if spec.kind == BarKind::Mem64Prefetchable && reg == low + 1 {
                let high_mask = (!(spec.size - 1) >> 32) as u32;
                *addr = (*addr & 0xffff_ffff) | u64::from(value & high_mask) << 32;
            }
        }
    }

    /// The window of each BAR that is in the address space: (address, size, BAR).
    fn mapped_bars(&self) -> Vec<(u64, u64, u8)> {
        if self.command() & COMMAND_MEMORY == 0 {
            return Vec::new();
        }
        let limit = |spec: &BarSpec| match spec.kind {
            BarKind::Mem32 => u64::from(u32::MAX),
            BarKind::Mem64Prefetchable => u64::MAX,
        };
        self.bars
            .iter()
            .zip(&self.bar_addr)
            .filter(|&(spec, &addr)| {
                addr != 0 && addr.checked_add(spec.size - 1).is_some_and(|last| last < limit(spec))
            })
            .map(|(spec, &addr)| (addr, spec.size, spec.index))
            .collect()
    }

    fn read(&self, offset: usize, size: usize) -> u32 {
        let mut value = 0u32;
        for i in (0..size).rev() {
            let at = offset + i;
            let byte = if (REG_BAR0..REG_BAR0 + 24).contains(&at) {
                (self.bar_register((at - REG_BAR0) / 4) >> (8 * ((at - REG_BAR0) % 4))) as u8
            } else {
                self.config[at]
            };
            value = value << 8 | u32::from(byte);
        }
        value
    }

    fn write<'tcx>(&mut self, offset: usize, size: usize, value: u32) -> InterpResult<'tcx> {
        if let Some(range) = self
            .unmodelled
            .iter()
            .find(|range| !range.is_empty() && range.start < offset + size && offset < range.end)
        {
            throw_unsup_format!(
                "a write to the configuration space of the PCI device in slot {} at {offset:#x}, in bytes {range:?} that KMiri does not model",
                self.slot
            );
        }
        for i in 0..size {
            let at = offset + i;
            let byte = (value >> (8 * i)) as u8;
            if (REG_BAR0..REG_BAR0 + 24).contains(&at) {
                let reg = (at - REG_BAR0) / 4;
                let shift = 8 * ((at - REG_BAR0) % 4);
                let old = self.bar_register(reg);
                // A byte write changes only that byte of the register.
                self.set_bar_register(reg, old & !(0xff << shift) | u32::from(byte) << shift);
            } else {
                self.config[at] = self.config[at] & !self.writable[at] | byte & self.writable[at];
            }
        }
        interp_ok(())
    }
}

/// A PCI host bridge with the devices on bus 0.
pub struct PciHost {
    ecam_base: u64,
    ecam_size: u64,
    devices: Vec<PciDevice>,
    /// The windows of the BARs in the address space: (address, size, index in
    /// `devices`, BAR register).
    windows: Vec<(u64, u64, usize, u8)>,
    /// The address register at port 0xcf8.
    config_address: u32,
}

impl PciHost {
    pub fn new(config: &PciConfigToml, functions: Vec<(u8, Box<dyn PciFunction>)>) -> Self {
        let mut devices = vec![PciDevice::new(0, Box::new(HostBridge))];
        let mut sorted = functions;
        sorted.sort_by_key(|(slot, _)| *slot);
        let (mut mem32, mut mem64) = (config.mem32_base, config.mem64_base);
        for (slot, function) in sorted {
            let mut device = PciDevice::new(slot, function);
            for (spec, addr) in device.bars.iter().zip(&mut device.bar_addr) {
                let pool = match spec.kind {
                    BarKind::Mem32 => &mut mem32,
                    BarKind::Mem64Prefetchable => &mut mem64,
                };
                // The config validation keeps the pools clear of the other
                // windows by giving each device `PCI_MEM32_PER_DEVICE` and
                // `PCI_MEM64_PER_DEVICE` bytes, from bases aligned to them.
                *addr = pool.next_multiple_of(spec.size);
                *pool = addr.checked_add(spec.size).expect("the BARs are below the end of the address space");
            }
            if !device.bars.is_empty() {
                device.config[REG_COMMAND] = COMMAND_MEMORY as u8;
            }
            devices.push(device);
        }
        let mut host = PciHost { ecam_base: config.ecam_base, ecam_size: config.ecam_size(), devices, windows: Vec::new(), config_address: 0 };
        host.update_windows();
        host
    }

    fn update_windows(&mut self) {
        self.windows = (0..self.devices.len())
            .flat_map(|index| {
                self.devices[index]
                    .mapped_bars()
                    .into_iter()
                    .map(move |(addr, size, bar)| (addr, size, index, bar))
            })
            .collect();
    }

    fn device(&self, bus: u32, devfn: u32) -> Option<usize> {
        if bus != 0 || devfn & 7 != 0 {
            return None;
        }
        self.devices.iter().position(|device| u32::from(device.slot) == devfn >> 3)
    }

    /// A read of `size` bytes of the configuration space.
    fn config_read(&self, bus: u32, devfn: u32, offset: usize, size: usize) -> u32 {
        let all_ones = u32::MAX >> (32 - 8 * size);
        match self.device(bus, devfn) {
            Some(index) if offset + size <= CONFIG_SIZE => self.devices[index].read(offset, size),
            _ => all_ones,
        }
    }

    fn config_write<'tcx>(
        &mut self,
        bus: u32,
        devfn: u32,
        offset: usize,
        size: usize,
        value: u32,
    ) -> InterpResult<'tcx> {
        if let Some(index) = self.device(bus, devfn)
            && offset + size <= CONFIG_SIZE
        {
            self.devices[index].write(offset, size, value)?;
            let device = &mut self.devices[index];
            let bus_master = device.bus_master();
            device.function.config_written(&device.config, bus_master)?;
            self.update_windows();
        }
        interp_ok(())
    }
}

impl Device for PciHost {
    /// The functions behind the host bridge may.
    fn does_dma(&self) -> bool {
        true
    }

    fn window(&self) -> (u64, u64) {
        (self.ecam_base, self.ecam_size)
    }

    fn claims(&self, paddr: u64, end: u64) -> bool {
        (end > self.ecam_base && paddr < self.ecam_base + self.ecam_size)
            || self.windows.iter().any(|&(addr, size, ..)| end > addr && paddr < addr + size)
    }

    fn window_at(&self, paddr: u64) -> Option<(u64, u64)> {
        // The configuration space, or the BAR of a function that is mapped there.
        std::iter::once((self.ecam_base, self.ecam_size))
            .chain(self.windows.iter().map(|&(addr, size, ..)| (addr, size)))
            .find(|&(base, size)| (base..base + size).contains(&paddr))
    }

    fn port_ranges(&self) -> Vec<(u16, u16)> {
        // Not 0xcf9, where q35's chipset has its reset control register (see
        // acpi_pm.rs; without q35's ACPI it floats). A 4-byte access at 0xcf8
        // is still this device's: the bus goes by an access's first port.
        vec![(PORT_ADDRESS, 1), (PORT_ADDRESS + 2, 2), (PORT_DATA, 4)]
    }

    fn access<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        access: &DeviceAccess<'tcx>,
        value: Option<u64>,
    ) -> InterpResult<'tcx, u64> {
        let (addr, size) = (access.paddr, access.size);
        if let Some(ty) = access.ty
            && !ty.is_integral()
        {
            throw_unsup_format!(
                "PCI: a volatile access of type `{ty}` at {addr:#x}; only integer accesses are modelled"
            );
        }
        if addr >= self.ecam_base && addr < self.ecam_base + self.ecam_size {
            let offset = addr - self.ecam_base;
            if access.end() > self.ecam_base + self.ecam_size || !matches!(size, 1 | 2 | 4) {
                throw_unsup_format!(
                    "PCI: a {size}-byte access at {addr:#x} to the configuration space; only 1, 2 and 4 bytes within it are modelled"
                );
            }
            let (bus, devfn, reg) = ((offset >> 20) as u32, (offset >> 12) as u32 & 0xff, offset as usize & 0xfff);
            if reg + size as usize > 0x1000 {
                throw_unsup_format!("PCI: an access at {addr:#x} crosses the end of a function's configuration space");
            }
            return match value {
                None => interp_ok(u64::from(self.config_read(bus, devfn, reg, size as usize))),
                Some(value) => {
                    self.config_write(bus, devfn, reg, size as usize, value as u32)?;
                    interp_ok(0)
                }
            };
        }
        let Some(&(base, bar_size, index, bar)) = self
            .windows
            .iter()
            .find(|&&(base, bar_size, ..)| addr >= base && addr < base + bar_size)
        else {
            throw_unsup_format!("PCI: an access at {addr:#x} overlaps no BAR in the address space");
        };
        if access.end() > base + bar_size {
            throw_unsup_format!(
                "PCI: a {size}-byte access at {addr:#x} crosses the edge of its BAR at {base:#x}"
            );
        }
        let device = &mut self.devices[index];
        let bus_master = device.bus_master();
        device.function.bar_access(this, bus_master, bar, addr - base, size, value)
    }

    fn port_access<'tcx>(
        &mut self,
        _this: &mut MiriInterpCx<'tcx>,
        port: u16,
        size: u64,
        value: Option<u32>,
    ) -> InterpResult<'tcx, u32> {
        if port < PORT_DATA {
            let within = u32::from(port - PORT_ADDRESS);
            if !matches!(size, 1 | 2 | 4) || within + size as u32 > 4 || within % size as u32 != 0 {
                throw_unsup_format!(
                    "PCI: a {size}-byte access at port {port:#x}, which crosses or is not aligned in the address register at {PORT_ADDRESS:#x}"
                );
            }
            // The part of the register the access covers.
            let mask = (u32::MAX >> (32 - 8 * size)) << (8 * within);
            return interp_ok(match value {
                None => (self.config_address & mask) >> (8 * within),
                Some(value) => {
                    self.config_address = self.config_address & !mask | value << (8 * within) & mask;
                    0
                }
            });
        }
        let within = u32::from(port - PORT_DATA);
        if !matches!(size, 1 | 2 | 4) || within + size as u32 > 4 || within % size as u32 != 0 {
            throw_unsup_format!("PCI: a {size}-byte access at port {port:#x}, which crosses or is not aligned in the data port");
        }
        let address = self.config_address;
        let (bus, devfn, reg) = ((address >> 16) & 0xff, (address >> 8) & 0xff, (address & 0xfc | within) as usize);
        let enabled = address & 1 << 31 != 0;
        match value {
            None if enabled => interp_ok(self.config_read(bus, devfn, reg, size as usize)),
            None => interp_ok(u32::MAX >> (32 - 8 * size)),
            Some(value) => {
                if enabled {
                    self.config_write(bus, devfn, reg, size as usize, value)?;
                }
                interp_ok(0)
            }
        }
    }

    fn take_msis(&mut self) -> Vec<(u8, u8, u8)> {
        let mut messages = Vec::new();
        for device in &mut self.devices {
            for msi in device.function.take_msis() {
                messages.push((device.slot, msi.dest, msi.vector));
            }
        }
        messages
    }

    fn next_event(&self) -> Option<u64> {
        self.devices.iter().filter_map(|device| device.function.next_event()).min()
    }

    fn advance<'tcx>(&mut self, this: &mut MiriInterpCx<'tcx>, now: u64) -> InterpResult<'tcx> {
        for device in &mut self.devices {
            let bus_master = device.bus_master();
            device.function.advance(this, bus_master, now)?;
        }
        interp_ok(())
    }
}
