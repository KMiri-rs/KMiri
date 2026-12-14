//@compile-flags: -Zkmiri-toml=dev/test_utils/acpi-q35.toml -Zmiri-permissive-provenance

//! With `[acpi] hardware_reduced = false` the ACPI tables (see acpi-tables)
//! are those of QEMU's q35 machine, for its fixed hardware (see acpi-q35-pm).
//! The RSDP has revision 0 and points to an RSDT with 32-bit addresses, in
//! q35's order (with `[pci]`, the MCFG after the HPET table). The
//! FADT, revision 3, points to a FACS, and gives the SCI (ISA IRQ 9), the SMI
//! command port 0xb2 with the ACPI enable and disable values 2 and 3, the PM1a
//! event and control blocks, the PM timer and GPE0 at ports 0x600, 0x604,
//! 0x608 and 0x620, the reset register at port 0xcf9 with the reset value
//! 0xf, and q35's flags; with `[i8042]` the boot flags have the 8042, and
//! they say there is no VGA and, without `[rtc]` (see rtc), no CMOS RTC. The DSDT
//! holds q35's sleep types of S3, S4 and S5. The MADT has, after the
//! override for the PIT, q35's overrides that make ISA IRQs 5, 9, 10 and 11
//! level-triggered and active high.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

unsafe extern "Rust" {
    fn kern_miri_acpi_rsdp() -> usize;
}

fn table(paddr: usize, len: usize) -> &'static [u8] {
    unsafe { std::slice::from_raw_parts(at(LINEAR + paddr), len) }
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap())
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
}

fn sum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |sum, &byte| sum.wrapping_add(byte))
}

/// The system description table at `paddr` with signature `sig`, checked.
fn sdt(paddr: usize, sig: &[u8; 4]) -> &'static [u8] {
    let header = table(paddr, 36);
    assert_eq!(&header[..4], sig);
    let sdt = table(paddr, u32_at(header, 4) as usize);
    assert_eq!(sum(sdt), 0, "checksum");
    sdt
}

fn main() {
    unsafe { prepare_paging() };
    let rsdp = table(unsafe { kern_miri_acpi_rsdp() }, 20);
    assert_eq!((&rsdp[..8], rsdp[15], sum(rsdp)), (&b"RSD PTR "[..], 0, 0), "ACPI 1.0 RSDP");
    let rsdt = sdt(u32_at(rsdp, 16) as usize, b"RSDT");
    assert_eq!(rsdt.len(), 36 + 4 * 4);
    let fadt = sdt(u32_at(rsdt, 36) as usize, b"FACP");
    let madt = sdt(u32_at(rsdt, 40) as usize, b"APIC");
    sdt(u32_at(rsdt, 44) as usize, b"HPET");
    sdt(u32_at(rsdt, 48) as usize, b"MCFG");

    assert_eq!((fadt.len(), fadt[8]), (244, 3), "ACPI 3.0 FADT");
    let facs_addr = u32_at(fadt, 36) as usize;
    assert_eq!(facs_addr % 64, 0, "FACS alignment");
    assert_eq!(u64_at(fadt, 132), 0, "no X_FIRMWARE_CTRL");
    let facs = table(facs_addr, 64);
    assert_eq!((&facs[..4], u32_at(facs, 4)), (&b"FACS"[..], 64));
    assert!(
        facs[8..].iter().all(|&byte| byte == 0),
        "no hardware signature, waking vector, global lock or flags"
    );
    assert_eq!(fadt[44], 1, "INT_MODEL");
    assert_eq!(u16_at(fadt, 46), 9, "SCI_INT");
    assert_eq!(u32_at(fadt, 48), 0xb2, "SMI_CMD");
    assert_eq!(fadt[52..54], [2, 3], "ACPI_ENABLE, ACPI_DISABLE");
    // PM1a_EVT_BLK, PM1b_EVT_BLK, PM1a_CNT_BLK, PM1b_CNT_BLK, PM2_CNT_BLK,
    // PM_TMR_BLK, GPE0_BLK, GPE1_BLK, and their lengths.
    let blocks: Vec<u32> = (56..88).step_by(4).map(|at| u32_at(fadt, at)).collect();
    assert_eq!(blocks, [0x600, 0, 0x604, 0, 0, 0x608, 0x620, 0]);
    assert_eq!(fadt[88..96], [4, 2, 0, 4, 16, 0, 0, 0], "block lengths");
    assert_eq!((u16_at(fadt, 96), u16_at(fadt, 98)), (0xfff, 0xfff), "no C2, no C3");
    assert_eq!(fadt[108], 0, "no RTC century index");
    assert_eq!(u16_at(fadt, 109), 1 << 1 | 1 << 2 | 1 << 5, "8042, no VGA, no CMOS RTC");
    let flags = 1 << 0 | 1 << 2 | 1 << 5 | 1 << 10 | 1 << 15;
    assert_eq!(
        u32_at(fadt, 112),
        flags,
        "WBINVD, PROC_C1, SLP_BUTTON, RESET_REG_SUP, USE_PLATFORM_CLOCK"
    );
    assert_eq!(
        fadt[116..129],
        [1, 8, 0, 0, 0xf9, 0x0c, 0, 0, 0, 0, 0, 0, 0xf],
        "RESET_REG, RESET_VALUE"
    );
    let dsdt = sdt(u64_at(fadt, 140) as usize, b"DSDT");
    assert_eq!(u32_at(fadt, 40) as u64, u64_at(fadt, 140));
    // X_PM1a_EVT_BLK, X_PM1a_CNT_BLK, X_PM_TMR_BLK and X_GPE0_BLK: system
    // I/O, with their widths in bits; the other blocks zero.
    assert_eq!(fadt[148..160], [1, 32, 0, 0, 0x00, 0x06, 0, 0, 0, 0, 0, 0]);
    assert_eq!(fadt[160..172], [0; 12]);
    assert_eq!(fadt[172..184], [1, 16, 0, 0, 0x04, 0x06, 0, 0, 0, 0, 0, 0]);
    assert_eq!(fadt[184..208], [0; 24]);
    assert_eq!(fadt[208..220], [1, 32, 0, 0, 0x08, 0x06, 0, 0, 0, 0, 0, 0]);
    assert_eq!(fadt[220..232], [1, 128, 0, 0, 0x20, 0x06, 0, 0, 0, 0, 0, 0]);
    assert_eq!(fadt[232..244], [0; 12]);

    // `Scope (\) { Name (_S3, Package (4) { 1, 1, 0, 0 })
    // Name (_S4, Package (4) { 2, 2, 0, 0 }) Name (_S5, Package (4) { 0, 0, 0, 0 }) }`
    assert_eq!(dsdt[8], 1, "DSDT revision");
    let s3 = [0x08, b'_', b'S', b'3', b'_', 0x12, 6, 4, 0x01, 0x01, 0, 0];
    let s4 = [0x08, b'_', b'S', b'4', b'_', 0x12, 8, 4, 0x0a, 2, 0x0a, 2, 0, 0];
    let s5 = [0x08, b'_', b'S', b'5', b'_', 0x12, 6, 4, 0, 0, 0, 0];
    let names = [&s3[..], &s4[..], &s5[..]].concat();
    assert_eq!(dsdt[36..40], [0x10, 3 + names.len() as u8, b'\\', 0]);
    assert_eq!(dsdt[40..], names);

    assert_eq!(u32_at(madt, 40), 0, "no PCAT_COMPAT");
    let entries = &madt[44..];
    assert_eq!(entries[..16], [0, 8, 0, 0, 1, 0, 0, 0, 0, 8, 1, 1, 1, 0, 0, 0]);
    assert_eq!(entries[16..28], [1, 12, 0, 0, 0, 0, 0xc0, 0xfe, 0, 0, 0, 0]);
    // ISA IRQ 0 is GSI 2 (the PIT), with the flags the bus defines; IRQs 5, 9,
    // 10 and 11 are GSIs 5, 9, 10 and 11, active high and level-triggered.
    let overrides: Vec<(u8, u32, u16)> = entries[28..]
        .chunks(10)
        .map(|entry| {
            assert_eq!(entry[..3], [2, 10, 0], "interrupt source override, ISA");
            (entry[3], u32_at(entry, 4), u16_at(entry, 8))
        })
        .collect();
    assert_eq!(overrides, [(0, 2, 0), (5, 5, 0xd), (9, 9, 0xd), (10, 10, 0xd), (11, 11, 0xd)]);
}
