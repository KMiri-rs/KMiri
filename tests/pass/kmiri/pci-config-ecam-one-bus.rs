//@compile-flags: -Zkmiri-toml=dev/test_utils/pci-one-bus.toml -Zmiri-permissive-provenance

//! `[pci]` with the default of one bus (`buses = 1`): the memory-mapped
//! configuration space is the 1 MiB of bus 0 and the MCFG table describes
//! buses 0 to 0. Bus 0 shows the same devices as with QEMU's 256 buses
//! (`pci-config-ecam.rs`). Past the window the machine has nothing: where bus 1
//! would be, a load reads 0 and a store is dropped, as at any address outside
//! RAM that is no device's. (QEMU's q35 has all 256 buses, and an absent
//! function of any of them reads all ones; a kernel that follows the MCFG
//! table does not look past bus 0 here.)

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
        assert_eq!(port_read(1, 0, 4), 0x1044_1af4);
        let read = |address: usize| at(LINEAR + address).cast::<u32>().read_volatile();
        assert_eq!(read(ecam_address(0, 31, 7, 0xffc)), 0xffff_ffff, "last function of bus 0");
        assert_eq!(read(ecam_address(1, 1, 0, 0)), 0, "bus 1");
        let command = ecam_read(1, 4, 2);
        at(LINEAR + ecam_address(1, 1, 0, 4)).cast::<u32>().write_volatile(0x6);
        assert_eq!(read(ecam_address(1, 1, 0, 4)), 0, "bus 1 after a write");
        assert_eq!(ecam_read(1, 4, 2), command, "the device on bus 0 is untouched");

        // The MCFG table: segment 0, buses 0 to 0.
        let rsdp = table(kern_miri_acpi_rsdp(), 36);
        let xsdt_addr = u64::from_le_bytes(rsdp[24..32].try_into().unwrap()) as usize;
        let xsdt = table(xsdt_addr, u32::from_le_bytes(table(xsdt_addr, 36)[4..8].try_into().unwrap()) as usize);
        let mcfg_addr = u64::from_le_bytes(xsdt[52..60].try_into().unwrap()) as usize;
        let header = table(mcfg_addr, 36);
        assert_eq!(&header[..4], b"MCFG");
        let mcfg = table(mcfg_addr, u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize);
        assert_eq!(mcfg.iter().fold(0u8, |sum, &byte| sum.wrapping_add(byte)), 0, "checksum");
        assert_eq!(u64::from_le_bytes(mcfg[44..52].try_into().unwrap()), ECAM as u64);
        assert_eq!(&mcfg[52..56], &[0, 0, 0, 0], "segment 0, buses 0 to 0");
    }
}
