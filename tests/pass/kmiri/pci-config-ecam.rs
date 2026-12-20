//@compile-flags: -Zkmiri-toml=dev/test_utils/pci.toml -Zmiri-permissive-provenance

//! The memory-mapped configuration space (ECAM) of `[pci]`: 4 KiB for each
//! function at `ecam_base` (QEMU's 0xb0000000) plus bus * 1 MiB + slot * 32 KiB
//! + function * 4 KiB.
//!
//! - It shows what the I/O ports show, for 1-, 2- and 4-byte accesses, and a
//!   write through one is seen through the other.
//! - A slot with no device, a function other than 0 and a bus other than 0 read
//!   as all ones, and their writes are dropped.
//! - Offsets from 0x100 (PCIe extended configuration space) are not modelled
//!   and read as all ones.
//! - The tables of `[acpi]` describe the window in an MCFG table.

#[path = "../../../dev/test_utils/pci_util.rs"]
mod utils;

use utils::*;

unsafe extern "Rust" {
    fn kern_miri_acpi_rsdp() -> usize;
}

fn table(paddr: usize, len: usize) -> &'static [u8] {
    unsafe { std::slice::from_raw_parts(at(LINEAR + paddr), len) }
}

fn main() {
    unsafe {
        paging();
        assert_eq!(ecam_read(0, 0, 4), 0x29c0_8086);
        assert_eq!(ecam_read(1, 0, 4), 0x1044_1af4);
        assert_eq!(ecam_read(2, 0, 2), 0x1af4);
        assert_eq!(ecam_read(2, 2, 2), 0x1042);
        assert_eq!(ecam_read(2, 3, 1), 0x10);
        assert_eq!(ecam_read(3, 0, 4), 0xffff_ffff, "no device");
        let read = |address: usize| at(LINEAR + address).cast::<u32>().read_volatile();
        assert_eq!(read(ecam_address(0, 2, 1, 0)), 0xffff_ffff, "function 1");
        assert_eq!(read(ecam_address(1, 2, 0, 0)), 0xffff_ffff, "bus 1");
        assert_eq!(read(ecam_address(0, 2, 0, 0x100)), 0xffff_ffff, "extended space");
        assert_eq!(read(ecam_address(255, 31, 7, 0xffc)), 0xffff_ffff);

        ecam_write(1, 4, 2, 0x4);
        assert_eq!(port_read(1, 4, 2), 0x4);
        port_write(1, 4, 2, 0x6);
        assert_eq!(ecam_read(1, 4, 2), 0x6);
        at(LINEAR + ecam_address(1, 2, 0, 4)).cast::<u32>().write_volatile(0xffff);
        assert_eq!(ecam_read(2, 4, 2), 0x2, "no device in bus 1");
        ecam_write(3, 4, 2, 0xffff);
        assert_eq!(ecam_read(3, 4, 2), 0xffff);

        // The MCFG table.
        let rsdp = table(kern_miri_acpi_rsdp(), 36);
        let xsdt_addr = u64::from_le_bytes(rsdp[24..32].try_into().unwrap()) as usize;
        let xsdt = table(xsdt_addr, u32::from_le_bytes(table(xsdt_addr, 36)[4..8].try_into().unwrap()) as usize);
        assert_eq!(xsdt.len(), 36 + 3 * 8);
        let mcfg_addr = u64::from_le_bytes(xsdt[52..60].try_into().unwrap()) as usize;
        let header = table(mcfg_addr, 36);
        assert_eq!(&header[..4], b"MCFG");
        let mcfg = table(mcfg_addr, u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize);
        assert_eq!(mcfg.iter().fold(0u8, |sum, &byte| sum.wrapping_add(byte)), 0, "checksum");
        assert_eq!(mcfg.len(), 36 + 8 + 16);
        assert_eq!(u64::from_le_bytes(mcfg[44..52].try_into().unwrap()), ECAM as u64);
        assert_eq!(&mcfg[52..56], &[0, 0, 0, 255], "segment 0, buses 0 to 255");
    }
}
