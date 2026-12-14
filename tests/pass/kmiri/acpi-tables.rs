//@compile-flags: -Zkmiri-toml=dev/test_utils/acpi.toml -Zmiri-permissive-provenance

//! The ACPI tables of `[acpi]`: `kern_miri_acpi_rsdp` returns the address of
//! an RSDP in reserved memory, from which the kernel reads the tables with
//! plain loads through any mapping, as a native kernel reads a firmware's.
//! The RSDP (revision 2) leads through the XSDT to the FADT and the MADT. The
//! FADT says the machine is hardware-reduced and has no 8042, VGA or (without
//! `[rtc]`, see rtc-microvm) CMOS RTC, and where its sleep control and status registers are (those of the
//! generic event device, see acpi-shutdown); the DSDT holds the sleep type of
//! S5; the MADT lists the local APIC of each of the 2 CPUs and the I/O APIC
//! with GSI base 0, and no 8259.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

unsafe extern "Rust" {
    fn kern_miri_acpi_rsdp() -> usize;
}

fn table(paddr: usize, len: usize) -> &'static [u8] {
    unsafe { std::slice::from_raw_parts(at(LINEAR + paddr), len) }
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
    let rsdp_addr = unsafe { kern_miri_acpi_rsdp() };
    assert_eq!(unsafe { kern_miri_acpi_rsdp() }, rsdp_addr, "same tables");
    assert_eq!(rsdp_addr % 16, 0);

    let rsdp = table(rsdp_addr, 36);
    assert_eq!(&rsdp[..8], b"RSD PTR ");
    assert_eq!(sum(&rsdp[..20]), 0, "checksum");
    assert_eq!(sum(rsdp), 0, "extended checksum");
    assert_eq!(rsdp[15], 2, "revision");

    let xsdt = sdt(u64_at(rsdp, 24) as usize, b"XSDT");
    assert_eq!(xsdt.len(), 36 + 2 * 8);
    let fadt = sdt(u64_at(xsdt, 36) as usize, b"FACP");
    let madt = sdt(u64_at(xsdt, 44) as usize, b"APIC");

    assert_eq!((fadt.len(), fadt[8]), (276, 6), "ACPI 6.0 FADT");
    assert_eq!(u32_at(fadt, 112), 1 << 20, "HW_REDUCED_ACPI");
    assert_eq!(u16::from_le_bytes([fadt[109], fadt[110]]), 1 << 2 | 1 << 5, "no VGA, no CMOS RTC");
    assert_eq!(&fadt[116..129], &[0; 13], "no reset register");
    let dsdt = sdt(u64_at(fadt, 140) as usize, b"DSDT");
    assert_eq!(u32_at(fadt, 40) as u64, u64_at(fadt, 140));
    // Generic addresses in system memory, 8 bits wide: 0xfea0_0200 and the byte after it.
    assert_eq!(fadt[244..256], [0, 8, 0, 0, 0x00, 0x02, 0xa0, 0xfe, 0, 0, 0, 0], "sleep control");
    assert_eq!(fadt[256..268], [0, 8, 0, 0, 0x01, 0x02, 0xa0, 0xfe, 0, 0, 0, 0], "sleep status");
    // `Scope (\) { Name (_S5, Package (4) { 5, 0, 0, 0 }) }`
    let s5 = [0x08, b'_', b'S', b'5', b'_', 0x12, 7, 4, 0x0a, 5, 0, 0, 0];
    assert_eq!(dsdt[36..40], [0x10, 3 + s5.len() as u8, b'\\', 0]);
    assert_eq!(dsdt[40..], s5);

    assert_eq!(u32_at(madt, 36), 0xfee0_0000, "local APIC address");
    assert_eq!(u32_at(madt, 40), 0, "no PCAT_COMPAT");
    let entries = &madt[44..];
    assert_eq!(entries[..16], [0, 8, 0, 0, 1, 0, 0, 0, 0, 8, 1, 1, 1, 0, 0, 0]);
    assert_eq!(entries[16..], [1, 12, 0, 0, 0, 0, 0xc0, 0xfe, 0, 0, 0, 0]);
}
