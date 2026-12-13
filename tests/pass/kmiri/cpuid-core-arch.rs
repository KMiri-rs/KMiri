//@compile-flags: -Zkmiri-toml=dev/test_utils/cpuid-no-tsc-frequency.toml

//! A kernel that reads CPUID through `core::arch::x86_64::__cpuid_count` (directly, or
//! through crates such as `raw-cpuid`) gets the same answers as from `kern_miri_cpuid`:
//! that function is the `cpuid` instruction in inline asm, and KMiri answers it from
//! its CPUID table, here with `tsc_frequency = false` in `[cpuid]`.

use std::arch::x86_64::{__cpuid, __cpuid_count};

unsafe extern "Rust" {
    fn kern_miri_cpuid(leaf: u32, subleaf: u32, regs: *mut [u32; 4]);
}

fn shim(leaf: u32, subleaf: u32) -> [u32; 4] {
    let mut regs = [0xdead_beef; 4];
    unsafe { kern_miri_cpuid(leaf, subleaf, &mut regs) };
    regs
}

fn core_arch(leaf: u32, subleaf: u32) -> [u32; 4] {
    let r = __cpuid_count(leaf, subleaf);
    [r.eax, r.ebx, r.ecx, r.edx]
}

fn main() {
    for leaf in [0, 1, 7, 0x15, 0x4000_0000, 0x8000_0000, 0x8000_0001] {
        for subleaf in [0, 1] {
            assert_eq!(core_arch(leaf, subleaf), shim(leaf, subleaf), "leaf {leaf:#x}.{subleaf}");
        }
    }

    let r = __cpuid(0);
    assert_eq!(r.eax, 0x15);
    let vendor: Vec<u8> = [r.ebx, r.edx, r.ecx].iter().flat_map(|r| r.to_le_bytes()).collect();
    assert_eq!(vendor, b"KMiriMachine");
    assert_eq!(core_arch(0x15, 0), [0; 4], "no TSC frequency");
    assert_eq!(__cpuid(0x8000_0001).edx, 1 << 20 | 1 << 29, "NX and long mode");
}
