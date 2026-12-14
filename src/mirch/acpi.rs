//! The ACPI tables of KMiri's x86 machine (`[acpi]` in the KMiri config).
//!
//! A native x86 kernel learns from the firmware's ACPI tables which interrupt
//! controllers the machine has, where they are, and which legacy devices it
//! lacks. KMiri builds these tables for its own machine, and the kernel's
//! native ACPI code reads them as it reads a firmware's. By default the
//! tables follow QEMU's `microvm` machine (`hw/i386/acpi-microvm.c`), which
//! describes a PC without PCI, legacy PIC or ISA devices:
//!
//! - RSDP, revision 2, pointing to the XSDT (no RSDT);
//! - XSDT listing the FADT and the MADT;
//! - FADT, revision 6, with hardware-reduced ACPI, and the sleep control and
//!   status registers of the Generic Event Device (`acpi_ged.rs`), through
//!   which a kernel turns the machine off. Unlike microvm's, its IA-PC boot
//!   flags say that the machine has no 8042 and no VGA, and it has no reset
//!   register: KMiri models none of them (the 8042 of `[i8042]` is a device
//!   of a PC with a BIOS, not of microvm). Without `[rtc]` (`mc146818.rs`)
//!   the boot flags also say that there is no CMOS RTC;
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
//! With `hardware_reduced = false` the machine has instead the ACPI fixed
//! hardware of QEMU's `q35` machine, the power management registers of its
//! ICH9 chipset (`acpi_pm.rs`), and the FACS, FADT, DSDT and MADT are as
//! q35's (`hw/i386/acpi-build.c`, `hw/acpi/aml-build.c`, QEMU 10.2.1):
//!
//! - FACS, as QEMU's `build_facs`: no hardware signature, waking vector,
//!   global lock or flags;
//! - FADT, revision 3: the FACS (32-bit address only, as QEMU's), the SCI on
//!   ISA IRQ 9, the SMI command port 0xb2 with the ACPI enable value 2 and
//!   the disable value 3 (as on q35 with SMM, as QEMU has it under TCG), the
//!   PM1a event block (4 bytes at port 0x600), the PM1a control block (2
//!   bytes at 0x604), the PM timer (4 bytes at 0x608, 24 bits), GPE0 (16
//!   bytes at 0x620), C2 and C3 not supported, and the flags WBINVD, PROC_C1,
//!   SLP_BUTTON, USE_PLATFORM_CLOCK and, with more than 8 CPUs,
//!   FORCE_APIC_CLUSTER_MODEL. The IA-PC boot flags have the 8042 with
//!   `[i8042]`, as q35's. The reset register is, as q35's, the reset control
//!   register of the chipset at port 0xcf9 with the reset value 0xf, and the
//!   flag RESET_REG_SUP is set. With `[rtc]` (`mc146818.rs`), as q35's, the
//!   flag RTC_S4 and the century at CMOS byte 0x32; without it neither, and
//!   the boot flags say there is no CMOS RTC. Unlike q35's, as KMiri models
//!   no VGA, the boot flags say there is none;
//! - DSDT: q35's sleep type packages, `\_S3` (1), `\_S4` (2) and `\_S5` (0),
//!   with revision 1 as q35's. Not the devices of q35's DSDT;
//! - MADT: as above, and, as q35's, interrupt source overrides that make ISA
//!   IRQs 5, 9 (the SCI), 10 and 11 level-triggered and active high. As
//!   above, and unlike q35's, no PCAT_COMPAT flag: KMiri has no 8259;
//! - RSDP, revision 0 (ACPI 1.0, 20 bytes), as q35's, pointing to an RSDT
//!   with the 32-bit addresses of the tables that the XSDT lists above, in
//!   q35's order: the FADT, the MADT, the HPET table, the MCFG.
//!
//! The tables lie in one page of firmware-reserved memory: at `base_addr`,
//! else at the start of the first reserved region of the memory map that
//! holds a page. The kernel finds them through `kern_miri_acpi_rsdp`, which
//! returns the address of the RSDP as a boot loader passes it to a kernel.
//! The page is one allocation, as the firmware's memory is memory like any
//! other; it is made when the kernel first asks for the RSDP.

use serde::Deserialize;

use super::{
    ACPI_GED_REGS_BASE, ACPI_GED_SLEEP_CTL, ACPI_GED_SLEEP_STS, ACPI_GED_SLP_TYP_S5,
    ACPI_PM_ACPI_DISABLE, ACPI_PM_ACPI_ENABLE, ACPI_PM_GPE0_BLK, ACPI_PM_GPE0_LEN,
    ACPI_PM_PM1A_CNT, ACPI_PM_PM1A_EVT, ACPI_PM_RESET_REG, ACPI_PM_RESET_VALUE, ACPI_PM_SCI_IRQ,
    ACPI_PM_SLP_TYP_S3, ACPI_PM_SLP_TYP_S4, ACPI_PM_SLP_TYP_S5, ACPI_PM_SMI_CMD, ACPI_PM_TMR,
    HpetConfigToml, IoApicConfigToml, PIT_IOAPIC_PIN, PciConfigToml, RTC_CENTURY, hpet_block_id,
};

/// `[acpi]` in the KMiri config.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AcpiConfigToml {
    /// The physical address of the tables, page-aligned and in a reserved
    /// region of the memory map. By default, the start of the first reserved
    /// region that holds a page.
    #[serde(default)]
    pub base_addr: Option<u64>,
    /// Whether the machine is hardware-reduced, as QEMU's `microvm` (the
    /// default), rather than having the ACPI fixed hardware of QEMU's `q35`.
    #[serde(default = "hardware_reduced_default")]
    pub hardware_reduced: bool,
}

fn hardware_reduced_default() -> bool {
    true
}

/// The size of the block that holds the tables.
pub const ACPI_BLOCK_SIZE: usize = 0x1000;

/// The XSDT, or with q35's tables the RSDT.
const XSDT_OFFSET: usize = 0x4c0;
/// 64-byte aligned, as the FACS must be.
const FACS_OFFSET: usize = 0x40;
const FADT_OFFSET: usize = 0x80;
const DSDT_OFFSET: usize = 0x200;
const MADT_OFFSET: usize = 0x260;
const MCFG_OFFSET: usize = 0x400;
const HPET_OFFSET: usize = 0x480;

const SDT_HEADER_LEN: usize = 36;
const FADT_LEN: usize = 276;
/// The length of a revision 3 FADT (ACPI 3.0), as q35's.
const FADT_Q35_LEN: usize = 244;
const FACS_LEN: u32 = 64;
const LOCAL_APIC_ADDR: u32 = 0xfee0_0000;

/// FADT flags: "WBINVD", "PROC_C1", "SLP_BUTTON", "RTC_S4",
/// "RESET_REG_SUP", "USE_PLATFORM_CLOCK", "FORCE_APIC_CLUSTER_MODEL" and
/// "HW_REDUCED_ACPI".
const FADT_WBINVD: u32 = 1 << 0;
const FADT_PROC_C1: u32 = 1 << 2;
const FADT_SLP_BUTTON: u32 = 1 << 5;
const FADT_RTC_S4: u32 = 1 << 7;
const FADT_RESET_REG_SUP: u32 = 1 << 10;
const FADT_USE_PLATFORM_CLOCK: u32 = 1 << 15;
const FADT_FORCE_APIC_CLUSTER_MODEL: u32 = 1 << 18;
const FADT_HW_REDUCED_ACPI: u32 = 1 << 20;
/// IA-PC boot architecture flags: "8042".
const IAPC_8042: u16 = 1 << 1;
/// IA-PC boot architecture flags: "VGA Not Present".
const IAPC_NO_VGA: u16 = 1 << 2;
/// IA-PC boot architecture flags: "CMOS RTC Not Present".
const IAPC_NO_CMOS_RTC: u16 = 1 << 5;
/// Generic address structure: the address spaces "System Memory" and
/// "System I/O".
const GAS_MEMORY: u8 = 0;
const GAS_IO: u8 = 1;
/// The ISA IRQs that q35's MADT makes level-triggered and active high
/// (QEMU's `ACPI_BUILD_PCI_IRQS`).
const Q35_LEVEL_IRQS: [u8; 4] = [5, 9, 10, 11];
/// MPS INTI flags: active high, level-triggered.
const INTI_ACTIVE_HIGH_LEVEL: u16 = 0xd;

/// The ACPI tables of a machine with `num_cpus` CPUs and the I/O APIC
/// `ioapic` (and the PCI host bridge `pci`, the HPET `hpet`, the PIT, the
/// 8042 and the RTC, if it has them), as `acpi` asks, to be placed at `base`.
/// The block is `ACPI_BLOCK_SIZE` bytes.
pub fn acpi_tables(
    base: u64,
    num_cpus: usize,
    acpi: &AcpiConfigToml,
    ioapic: &IoApicConfigToml,
    pci: Option<&PciConfigToml>,
    hpet: Option<&HpetConfigToml>,
    pit: bool,
    i8042: bool,
    rtc: bool,
) -> Vec<u8> {
    let mut block = vec![0u8; ACPI_BLOCK_SIZE];
    let addr = |offset: usize| base + offset as u64;
    let q35 = !acpi.hardware_reduced;

    // DSDT: `Scope (\) { Name (_S5, Package (4) { 5, 0, 0, 0 }) }` (microvm),
    // or q35's `\_S3`, `\_S4` and `\_S5`, as QEMU's AML builder encodes them
    // (ACPI 6.0, section 20.2): ScopeOp, PkgLength, the root (RootChar and
    // NullName); for each, NameOp, the name, PackageOp, PkgLength,
    // NumElements 4, then the elements, the first two the sleep type: 0 as
    // ZeroOp, 1 as OneOp, others as BytePrefix and the byte.
    let sleep_type = |name: &[u8; 4], typ: u8| {
        let typ = match typ {
            0 => vec![0x00],
            1 => vec![0x01],
            _ => vec![0x0a, typ],
        };
        let mut elements = typ.clone();
        elements.extend_from_slice(&typ);
        elements.extend_from_slice(&[0x00, 0x00]);
        let mut decl = vec![0x08];
        decl.extend_from_slice(name);
        decl.extend_from_slice(&[0x12, u8::try_from(2 + elements.len()).unwrap(), 0x04]);
        decl.extend_from_slice(&elements);
        decl
    };
    let names = if q35 {
        [
            sleep_type(b"_S3_", ACPI_PM_SLP_TYP_S3),
            sleep_type(b"_S4_", ACPI_PM_SLP_TYP_S4),
            sleep_type(b"_S5_", ACPI_PM_SLP_TYP_S5),
        ]
        .concat()
    } else {
        // microvm's S5 package has 0 as the PM1b sleep type.
        vec![0x08, b'_', b'S', b'5', b'_', 0x12, 0x07, 0x04, 0x0a, ACPI_GED_SLP_TYP_S5, 0, 0, 0]
    };
    let mut aml = vec![0x10, u8::try_from(3 + names.len()).unwrap(), b'\\', 0x00];
    aml.extend_from_slice(&names);
    let dsdt = sdt(b"DSDT", if q35 { 1 } else { 2 }, &aml);

    // FACS (ACPI 3.0, Table 5-11), as QEMU's `build_facs`: the signature, the
    // length, and zeros. It has no checksum.
    let facs = q35.then(|| {
        let mut facs = vec![0u8; FACS_LEN as usize];
        facs[0..4].copy_from_slice(b"FACS");
        facs[4..8].copy_from_slice(&FACS_LEN.to_le_bytes());
        facs
    });

    // FADT (ACPI 6.0, Table 5.9). Offsets are from the start of the table.
    let mut fadt = vec![0u8; if q35 { FADT_Q35_LEN } else { FADT_LEN } - SDT_HEADER_LEN];
    let mut put = |offset: usize, bytes: &[u8]| {
        let at = offset - SDT_HEADER_LEN;
        fadt[at..at + bytes.len()].copy_from_slice(bytes);
    };
    // A generic address structure: the address space, the bit width, no bit
    // offset or access size, the address.
    let gas = |space: u8, bits: u8, addr: u64| {
        let mut gas = [0u8; 12];
        gas[0] = space;
        gas[1] = bits;
        gas[4..].copy_from_slice(&addr.to_le_bytes());
        gas
    };
    put(40, &(addr(DSDT_OFFSET) as u32).to_le_bytes()); // DSDT
    put(140, &addr(DSDT_OFFSET).to_le_bytes()); // X_DSDT
    let no_rtc = if rtc { 0 } else { IAPC_NO_CMOS_RTC };
    if q35 {
        put(36, &(addr(FACS_OFFSET) as u32).to_le_bytes()); // FIRMWARE_CTRL
        put(44, &[1]); // INT_MODEL: multiple APIC
        put(46, &u16::from(ACPI_PM_SCI_IRQ).to_le_bytes()); // SCI_INT
        put(48, &u32::from(ACPI_PM_SMI_CMD).to_le_bytes()); // SMI_CMD
        put(52, &[ACPI_PM_ACPI_ENABLE, ACPI_PM_ACPI_DISABLE]); // ACPI_ENABLE, ACPI_DISABLE
        put(56, &u32::from(ACPI_PM_PM1A_EVT).to_le_bytes()); // PM1a_EVT_BLK
        put(64, &u32::from(ACPI_PM_PM1A_CNT).to_le_bytes()); // PM1a_CNT_BLK
        put(76, &u32::from(ACPI_PM_TMR).to_le_bytes()); // PM_TMR_BLK
        put(80, &u32::from(ACPI_PM_GPE0_BLK).to_le_bytes()); // GPE0_BLK
        // PM1_EVT_LEN, PM1_CNT_LEN, PM2_CNT_LEN, PM_TMR_LEN, GPE0_BLK_LEN.
        put(88, &[4, 2, 0, 4, ACPI_PM_GPE0_LEN]);
        put(96, &0xfffu16.to_le_bytes()); // P_LVL2_LAT: C2 not supported
        put(98, &0xfffu16.to_le_bytes()); // P_LVL3_LAT: C3 not supported
        if rtc {
            put(108, &[RTC_CENTURY]); // CENTURY
        }
        let i8042 = if i8042 { IAPC_8042 } else { 0 };
        put(109, &(i8042 | IAPC_NO_VGA | no_rtc).to_le_bytes()); // IAPC_BOOT_ARCH
        let cluster = if num_cpus > 8 { FADT_FORCE_APIC_CLUSTER_MODEL } else { 0 };
        let rtc_s4 = if rtc { FADT_RTC_S4 } else { 0 };
        let flags = FADT_WBINVD
            | FADT_PROC_C1
            | FADT_SLP_BUTTON
            | rtc_s4
            | FADT_RESET_REG_SUP
            | FADT_USE_PLATFORM_CLOCK
            | cluster;
        put(112, &flags.to_le_bytes()); // Flags
        put(116, &gas(GAS_IO, 8, ACPI_PM_RESET_REG.into())); // RESET_REG
        put(128, &[ACPI_PM_RESET_VALUE]); // RESET_VALUE
        put(148, &gas(GAS_IO, 32, ACPI_PM_PM1A_EVT.into())); // X_PM1a_EVT_BLK
        put(172, &gas(GAS_IO, 16, ACPI_PM_PM1A_CNT.into())); // X_PM1a_CNT_BLK
        put(208, &gas(GAS_IO, 32, ACPI_PM_TMR.into())); // X_PM_TMR_BLK
        put(220, &gas(GAS_IO, ACPI_PM_GPE0_LEN * 8, ACPI_PM_GPE0_BLK.into())); // X_GPE0_BLK
    } else {
        put(109, &(IAPC_NO_VGA | no_rtc).to_le_bytes()); // IAPC_BOOT_ARCH
        put(112, &FADT_HW_REDUCED_ACPI.to_le_bytes()); // Flags
        // SLEEP_CONTROL_REG and SLEEP_STATUS_REG: in system memory, 8 bits
        // wide, as microvm's.
        put(244, &gas(GAS_MEMORY, 8, ACPI_GED_REGS_BASE + ACPI_GED_SLEEP_CTL));
        put(256, &gas(GAS_MEMORY, 8, ACPI_GED_REGS_BASE + ACPI_GED_SLEEP_STS));
    }
    let fadt = sdt(b"FACP", if q35 { 3 } else { 6 }, &fadt);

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
    // Interrupt Source Override: type 2, length 10, bus 0 (ISA), the source
    // IRQ, its global system interrupt, the flags.
    let mut source_override = |irq: u8, gsi: u32, flags: u16| {
        madt.extend_from_slice(&[2, 10, 0, irq]);
        madt.extend_from_slice(&gsi.to_le_bytes());
        madt.extend_from_slice(&flags.to_le_bytes());
    };
    if pit {
        // Flags 0: as the bus defines.
        source_override(0, PIT_IOAPIC_PIN, 0);
    }
    if q35 {
        for irq in Q35_LEVEL_IRQS {
            source_override(irq, irq.into(), INTI_ACTIVE_HIGH_LEVEL);
        }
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

    // XSDT: the FADT, the MADT, the MCFG and the HPET table; or q35's RSDT,
    // with 32-bit addresses, in QEMU's order: the FADT, the MADT, the HPET
    // table and the MCFG.
    let mut entries = vec![FADT_OFFSET, MADT_OFFSET];
    let (mcfg_at, hpet_at) =
        (mcfg.is_some().then_some(MCFG_OFFSET), hpet.is_some().then_some(HPET_OFFSET));
    if q35 {
        entries.extend(hpet_at.into_iter().chain(mcfg_at));
    } else {
        entries.extend(mcfg_at.into_iter().chain(hpet_at));
    }
    let root = if q35 {
        let entries: Vec<u8> =
            entries.iter().flat_map(|&at| (addr(at) as u32).to_le_bytes()).collect();
        sdt(b"RSDT", 1, &entries)
    } else {
        let entries: Vec<u8> = entries.iter().flat_map(|&at| addr(at).to_le_bytes()).collect();
        sdt(b"XSDT", 1, &entries)
    };

    // RSDP (ACPI 6.0, Section 5.2.5.3): revision 2 with the XSDT, or q35's,
    // revision 0 (the first 20 bytes) with the RSDT.
    let mut rsdp = vec![0u8; if q35 { 20 } else { 36 }];
    rsdp[0..8].copy_from_slice(b"RSD PTR ");
    rsdp[9..15].copy_from_slice(OEM_ID);
    if q35 {
        rsdp[16..20].copy_from_slice(&(addr(XSDT_OFFSET) as u32).to_le_bytes()); // RsdtAddress
    } else {
        rsdp[15] = 2; // Revision
        rsdp[20..24].copy_from_slice(&36u32.to_le_bytes()); // Length
        rsdp[24..32].copy_from_slice(&addr(XSDT_OFFSET).to_le_bytes()); // XsdtAddress
    }
    rsdp[8] = checksum(&rsdp[..20]);
    if !q35 {
        rsdp[32] = checksum(&rsdp);
    }

    assert!(MADT_OFFSET + madt.len() <= MCFG_OFFSET, "too many CPUs for the MADT");
    let tables = [
        (0, rsdp),
        (XSDT_OFFSET, root),
        (FADT_OFFSET, fadt),
        (DSDT_OFFSET, dsdt),
        (MADT_OFFSET, madt),
    ]
    .into_iter()
    .chain(facs.map(|facs| (FACS_OFFSET, facs)))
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
