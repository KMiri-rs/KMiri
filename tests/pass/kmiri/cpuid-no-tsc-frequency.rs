//@compile-flags: -Zkmiri-toml=dev/test_utils/cpuid-no-tsc-frequency.toml

//! With `tsc_frequency = false` in `[cpuid]`, leaf 0x15 reads as zeros: the
//! CPU does not enumerate the TSC frequency. The other leaves are unchanged.

use std::arch::x86_64::__cpuid_count;

fn cpuid(leaf: u32) -> [u32; 4] {
    let r = __cpuid_count(leaf, 0);
    [r.eax, r.ebx, r.ecx, r.edx]
}

fn main() {
    assert_eq!(cpuid(0)[0], 0x15);
    assert_eq!(cpuid(0x15), [0; 4]);
    assert_ne!(cpuid(1)[3] & 1 << 4, 0, "the CPU has a TSC");
}
