//@compile-flags: -Zkmiri-toml=dev/test_utils/cpuid-no-tsc-frequency.toml

//! A kernel reads CPUID through `core::arch::x86_64::__cpuid_count` (directly, or
//! through crates such as `raw-cpuid`): that function is the `cpuid` instruction in
//! inline asm, and KMiri answers it from its CPUID table, here with
//! `tsc_frequency = false` in `[cpuid]`.

use std::arch::x86_64::{__cpuid, __cpuid_count};

fn core_arch(leaf: u32, subleaf: u32) -> [u32; 4] {
    let r = __cpuid_count(leaf, subleaf);
    [r.eax, r.ebx, r.ecx, r.edx]
}

fn main() {
    let r = __cpuid(0);
    assert_eq!(r.eax, 0x15);
    let vendor: Vec<u8> = [r.ebx, r.edx, r.ecx].iter().flat_map(|r| r.to_le_bytes()).collect();
    assert_eq!(vendor, b"KMiriMachine");
    assert_eq!(core_arch(0x15, 0), [0; 4], "no TSC frequency");
    assert_eq!(__cpuid(0x8000_0001).edx, 1 << 20 | 1 << 29, "NX and long mode");
}
