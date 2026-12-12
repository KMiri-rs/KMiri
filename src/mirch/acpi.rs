//! The ACPI tables of KMiri's x86 machine (`[acpi]` in the KMiri config).
//!
//! A native x86 kernel learns from the firmware's ACPI tables which interrupt
//! controllers the machine has, where they are, and which legacy devices it
//! lacks. KMiri builds these tables for its own machine, and the kernel's
//! native ACPI code reads them as it reads a firmware's. The tables follow
//! QEMU's `microvm` machine (`hw/i386/acpi-microvm.c`), which describes a PC
//! without PCI, legacy PIC or ISA devices:
//!
//! - RSDP, revision 2, pointing to the XSDT (no RSDT);
//! - XSDT listing the FADT and the MADT;
//! - FADT, revision 6, with hardware-reduced ACPI, and the sleep control and
//!   status registers of the Generic Event Device (`acpi_ged.rs`), through
//!   which a kernel turns the machine off. Unlike microvm's, its IA-PC boot
//!   flags say that the machine has no 8042, no VGA and no CMOS RTC, and it
//!   has no reset register: KMiri models none of them (the 8042 of `[i8042]`
//!   is a device of a PC with a BIOS, not of microvm);
//! - DSDT: as microvm's, `\_S5`, the package of the S5 sleep type of the
//!   Generic Event Device. Not the devices of microvm's `\_SB` scope: the
//!   Generic Event Device itself, the power button, VirtIO MMIO transports;
//! - MADT: the local APIC at `0xfee0_0000`, one enabled local APIC per CPU
//!   with the CPU number as processor UID and APIC ID (KMiri's CPU numbers are
//!   the APIC IDs), and the I/O APIC of `[ioapic]` with GSI base 0. Its flags
//!   say there is no 8259 PIC. Like microvm's it has no interrupt source
//!   overrides, except with `[pit]` the one that QEMU's PC machines have for
//!   the PIT: ISA IRQ 0 is global system interrupt 2. It has no local APIC
//!   NMI entry: KMiri models no NMI;
//! - with `[pci]`, an MCFG table (PCI Firmware Specification, section 4.1.2)
//!   with the one allocation of the memory-mapped configuration space,
//!   segment 0, buses 0 to `buses` - 1 of `[pci]` (QEMU's `q35`: 0 to 255);
//! - with `[hpet]`, an HPET table (IA-PC HPET Specification 1.0a, section
//!   3.2.4) as QEMU's `build_hpet` writes it: the event timer block ID (the
//!   low half of the capabilities register), the base address in system
//!   memory, HPET number 0, minimum clock tick 0 and no page protection.
//!
//! The tables lie in one page of firmware-reserved memory: at `base_addr`,
//! else at the start of the first reserved region of the memory map that
//! holds a page. The kernel finds them through `kern_miri_acpi_rsdp`, which
//! returns the address of the RSDP as a boot loader passes it to a kernel.
//! The page is one allocation, as the firmware's memory is memory like any
//! other; it is made when the kernel first asks for the RSDP.

use serde::Deserialize;

use super::{
    ACPI_GED_REGS_BASE, ACPI_GED_SLEEP_CTL, ACPI_GED_SLEEP_STS, ACPI_GED_SLP_TYP_S5, HpetConfigToml,
    IoApicConfigToml, PIT_IOAPIC_PIN, PciConfigToml, hpet_block_id,
};

/// `[acpi]` in the KMiri config.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AcpiConfigToml {
    /// The physical address of the tables, page-aligned and in a reserved
    /// region of the memory map. By default, the start of the first reserved
    /// region that holds a page.
    #[serde(default)]
    pub base_addr: Option<u64>,
}

/// The size of the block that holds the tables.
pub const ACPI_BLOCK_SIZE: usize = 0x1000;

const XSDT_OFFSET: usize = 0x4c0;
const FADT_OFFSET: usize = 0x80;
const DSDT_OFFSET: usize = 0x200;
const MADT_OFFSET: usize = 0x240;
const MCFG_OFFSET: usize = 0x400;
const HPET_OFFSET: usize = 0x480;

const SDT_HEADER_LEN: usize = 36;
const FADT_LEN: usize = 276;
const LOCAL_APIC_ADDR: u32 = 0xfee0_0000;

/// FADT flags: "HW_REDUCED_ACPI".
const FADT_HW_REDUCED_ACPI: u32 = 1 << 20;
/// IA-PC boot architecture flags: "VGA Not Present".
const IAPC_NO_VGA: u16 = 1 << 2;
/// IA-PC boot architecture flags: "CMOS RTC Not Present".
const IAPC_NO_CMOS_RTC: u16 = 1 << 5;

/// The ACPI tables of a machine with `num_cpus` CPUs and the I/O APIC
/// `ioapic` (and the PCI host bridge `pci`, the HPET `hpet` and the PIT, if
/// it has them), to be placed at `base`. The block is `ACPI_BLOCK_SIZE` bytes.
pub fn acpi_tables(
    base: u64,
    num_cpus: usize,
    ioapic: &IoApicConfigToml,
    pci: Option<&PciConfigToml>,
    hpet: Option<&HpetConfigToml>,
    pit: bool,
) -> Vec<u8> {
    let mut block = vec![0u8; ACPI_BLOCK_SIZE];
    let addr = |offset: usize| base + offset as u64;

    // DSDT: `Scope (\) { Name (_S5, Package (4) { 5, 0, 0, 0 }) }`, as QEMU's
    // AML builder encodes it (ACPI 6.0, section 20.2): ScopeOp, PkgLength,
    // the root (RootChar and NullName); NameOp, `_S5_`; PackageOp, PkgLength,
    // NumElements 4, then BytePrefix 5 and three ZeroOps.
    let s5 = [0x08, b'_', b'S', b'5', b'_', 0x12, 0x07, 0x04, 0x0a, ACPI_GED_SLP_TYP_S5, 0, 0, 0];
    let mut aml = vec![0x10, u8::try_from(3 + s5.len()).unwrap(), b'\\', 0x00];
    aml.extend_from_slice(&s5);
    let dsdt = sdt(b"DSDT", 2, &aml);

    // FADT (ACPI 6.0, Table 5.9). Offsets are from the start of the table.
    let mut fadt = vec![0u8; FADT_LEN - SDT_HEADER_LEN];
    let mut put = |offset: usize, bytes: &[u8]| {
        let at = offset - SDT_HEADER_LEN;
        fadt[at..at + bytes.len()].copy_from_slice(bytes);
    };
    put(40, &(addr(DSDT_OFFSET) as u32).to_le_bytes()); // DSDT
    put(109, &(IAPC_NO_VGA | IAPC_NO_CMOS_RTC).to_le_bytes()); // IAPC_BOOT_ARCH
    put(112, &FADT_HW_REDUCED_ACPI.to_le_bytes()); // Flags
    put(140, &addr(DSDT_OFFSET).to_le_bytes()); // X_DSDT
    // SLEEP_CONTROL_REG and SLEEP_STATUS_REG: generic address structures in
    // system memory, 8 bits wide, as microvm's.
    let gas = |addr: u64| {
        let mut gas = [0u8; 12];
        gas[1] = 8;
        gas[4..].copy_from_slice(&addr.to_le_bytes());
        gas
    };
    put(244, &gas(ACPI_GED_REGS_BASE + ACPI_GED_SLEEP_CTL));
    put(256, &gas(ACPI_GED_REGS_BASE + ACPI_GED_SLEEP_STS));
    let fadt = sdt(b"FACP", 6, &fadt);

    // MADT (ACPI 6.0, Section 5.2.12).
    let mut madt = Vec::new();
    madt.extend_from_slice(&LOCAL_APIC_ADDR.to_le_bytes());
    madt.extend_from_slice(&0u32.to_le_bytes()); // Flags: no PCAT_COMPAT
    for cpu in 0..num_cpus {
        let id = u8::try_from(cpu).expect("an xAPIC ID is 8 bits");
        // Processor Local APIC: type 0, length 8, UID, APIC ID, flags (enabled).
        madt.extend_from_slice(&[0, 8, id, id]);
        madt.extend_from_slice(&1u32.to_le_bytes());
    }
    // I/O APIC: type 1, length 12, ID, reserved, address, GSI base.
    madt.extend_from_slice(&[1, 12, ioapic.id, 0]);
    madt.extend_from_slice(&(ioapic.base_addr as u32).to_le_bytes());
    madt.extend_from_slice(&0u32.to_le_bytes());
    if pit {
        // Interrupt Source Override: type 2, length 10, bus 0 (ISA), source
        // IRQ 0, its global system interrupt, flags 0 (as the bus defines).
        madt.extend_from_slice(&[2, 10, 0, 0]);
        madt.extend_from_slice(&PIT_IOAPIC_PIN.to_le_bytes());
        madt.extend_from_slice(&0u16.to_le_bytes());
    }
    let madt = sdt(b"APIC", 3, &madt);

    // MCFG: 8 reserved bytes, then one allocation structure: the base
    // address, the segment group, the first and last bus, 4 reserved bytes.
    let mcfg = pci.map(|pci| {
        let mut body = vec![0u8; 8];
        body.extend_from_slice(&pci.ecam_base.to_le_bytes());
        body.extend_from_slice(&0u16.to_le_bytes());
        body.extend_from_slice(&[0, (pci.buses - 1) as u8]);
        body.extend_from_slice(&0u32.to_le_bytes());
        sdt(b"MCFG", 1, &body)
    });

    // HPET: the event timer block ID, the base address (a generic address
    // structure: system memory, no bit width, offset or access size), the
    // HPET number, the minimum clock tick and the page protection.
    let hpet = hpet.map(|hpet| {
        let mut body = Vec::new();
        body.extend_from_slice(&hpet_block_id(hpet).to_le_bytes());
        body.extend_from_slice(&[0, 0, 0, 0]);
        body.extend_from_slice(&hpet.base_addr.to_le_bytes());
        body.push(0);
        body.extend_from_slice(&0u16.to_le_bytes());
        body.push(0);
        sdt(b"HPET", 1, &body)
    });

    // XSDT: the FADT, the MADT, the MCFG and the HPET table.
    let mut xsdt = Vec::new();
    xsdt.extend_from_slice(&addr(FADT_OFFSET).to_le_bytes());
    xsdt.extend_from_slice(&addr(MADT_OFFSET).to_le_bytes());
    if mcfg.is_some() {
        xsdt.extend_from_slice(&addr(MCFG_OFFSET).to_le_bytes());
    }
    if hpet.is_some() {
        xsdt.extend_from_slice(&addr(HPET_OFFSET).to_le_bytes());
    }
    let xsdt = sdt(b"XSDT", 1, &xsdt);

    // RSDP (ACPI 6.0, Section 5.2.5.3).
    let mut rsdp = vec![0u8; 36];
    rsdp[0..8].copy_from_slice(b"RSD PTR ");
    rsdp[9..15].copy_from_slice(OEM_ID);
    rsdp[15] = 2; // Revision
    rsdp[20..24].copy_from_slice(&36u32.to_le_bytes()); // Length
    rsdp[24..32].copy_from_slice(&addr(XSDT_OFFSET).to_le_bytes());
    rsdp[8] = checksum(&rsdp[..20]);
    rsdp[32] = checksum(&rsdp);

    assert!(MADT_OFFSET + madt.len() <= MCFG_OFFSET, "too many CPUs for the MADT");
    let tables = [(0, rsdp), (XSDT_OFFSET, xsdt), (FADT_OFFSET, fadt), (DSDT_OFFSET, dsdt), (MADT_OFFSET, madt)]
        .into_iter()
        .chain(mcfg.map(|mcfg| (MCFG_OFFSET, mcfg)))
        .chain(hpet.map(|hpet| (HPET_OFFSET, hpet)));
    let mut end = 0;
    let mut tables: Vec<_> = tables.collect();
    tables.sort_by_key(|&(offset, _)| offset);
    for (offset, table) in tables {
        assert!(end <= offset, "the ACPI table at {offset:#x} overlaps the one before it");
        end = offset + table.len();
        block[offset..end].copy_from_slice(&table);
    }
    block
}

const OEM_ID: &[u8; 6] = b"KMIRI ";

/// A system description table: the header (ACPI 6.0, Table 5.4) and `body`.
fn sdt(signature: &[u8; 4], revision: u8, body: &[u8]) -> Vec<u8> {
    let len = SDT_HEADER_LEN + body.len();
    let mut table = Vec::with_capacity(len);
    table.extend_from_slice(signature);
    table.extend_from_slice(&u32::try_from(len).unwrap().to_le_bytes());
    table.push(revision);
    table.push(0); // Checksum, set below
    table.extend_from_slice(OEM_ID);
    table.extend_from_slice(b"KMIRIMCH"); // OEM Table ID
    table.extend_from_slice(&1u32.to_le_bytes()); // OEM Revision
    table.extend_from_slice(b"KMRI"); // Creator ID
    table.extend_from_slice(&1u32.to_le_bytes()); // Creator Revision
    table.extend_from_slice(body);
    table[9] = checksum(&table);
    table
}

/// The byte that makes the bytes of `bytes` sum to zero, with its own place
/// in `bytes` still zero.
fn checksum(bytes: &[u8]) -> u8 {
    0u8.wrapping_sub(bytes.iter().fold(0u8, |sum, &byte| sum.wrapping_add(byte)))
}
