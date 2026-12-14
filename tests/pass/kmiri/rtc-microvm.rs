//@compile-flags: -Zkmiri-toml=dev/test_utils/rtc-microvm.toml -Zmiri-permissive-provenance

//! `[rtc]` without `base`, under isolation: the clock starts at 2000-01-01
//! 00:00:00 UTC, so that a run is reproducible. With microvm's ACPI tables
//! the CMOS memory holds the RAM size and the number of CPUs, but not q35's
//! boot order and equipment; the FADT, as microvm's, has no century byte, and
//! its boot flags no longer say there is no CMOS RTC.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/rtc.rs"]
mod rtc;

use rtc::*;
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

fn main() {
    unsafe { prepare_paging() };
    // 2000-01-01 00:00:00, a Saturday (7).
    assert_eq!(TIME.map(read), [0x00, 0x00, 0x00, 0x07, 0x01, 0x01, 0x00, 0x20]);
    // 128 MiB of RAM and 2 CPUs: as in rtc, and one CPU besides the first.
    let memory = [0x15, 0x16, 0x17, 0x18, 0x30, 0x31, 0x34, 0x35, 0x5b, 0x5c, 0x5d, 0x5f];
    assert_eq!(memory.map(read), [0x80, 0x02, 0xff, 0xff, 0xff, 0xff, 0x00, 0x07, 0, 0, 0, 1]);
    assert_eq!([0x3d, 0x38, 0x14].map(read), [0, 0, 0]);

    let xsdt = table(u64_at(table(unsafe { kern_miri_acpi_rsdp() }, 36), 24) as usize, 52);
    let fadt = table(u64_at(xsdt, 36) as usize, 276);
    assert_eq!(&fadt[..4], b"FACP");
    assert_eq!(fadt[108], 0, "no century byte");
    assert_eq!(u16::from_le_bytes([fadt[109], fadt[110]]), 1 << 2, "no VGA");
    assert_eq!(u32_at(fadt, 112), 1 << 20, "HW_REDUCED_ACPI");
}
