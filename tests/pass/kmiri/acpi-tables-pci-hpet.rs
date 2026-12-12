//@compile-flags: -Zkmiri-toml=dev/test_utils/acpi-pci-hpet.toml -Zmiri-permissive-provenance

//! With a PCI host bridge and an HPET the ACPI tables (see acpi-tables) also
//! have an MCFG and an HPET table: the XSDT lists four tables, and every table
//! has its signature and a checksum that holds.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

unsafe extern "Rust" {
    fn kern_miri_acpi_rsdp() -> usize;
}

fn table(paddr: usize, len: usize) -> &'static [u8] {
    unsafe { std::slice::from_raw_parts(at(LINEAR + paddr), len) }
}

fn sum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |sum, &byte| sum.wrapping_add(byte))
}

/// The system description table at `paddr`, checked: its signature.
fn sdt(paddr: usize) -> (&'static [u8], [u8; 4]) {
    let header = table(paddr, 36);
    let len = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
    let sdt = table(paddr, len);
    assert_eq!(sum(sdt), 0, "checksum of {:?}", std::str::from_utf8(&header[..4]));
    (sdt, header[..4].try_into().unwrap())
}

fn main() {
    unsafe { prepare_paging() };
    let rsdp = table(unsafe { kern_miri_acpi_rsdp() }, 36);
    assert_eq!(sum(rsdp), 0);
    let (xsdt, signature) = sdt(u64::from_le_bytes(rsdp[24..32].try_into().unwrap()) as usize);
    assert_eq!(&signature, b"XSDT");
    let signatures: Vec<[u8; 4]> = xsdt[36..]
        .chunks(8)
        .map(|entry| sdt(u64::from_le_bytes(entry.try_into().unwrap()) as usize).1)
        .collect();
    assert_eq!(signatures, [*b"FACP", *b"APIC", *b"MCFG", *b"HPET"]);
}
