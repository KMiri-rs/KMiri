//@compile-flags: -Zkmiri-toml=dev/test_utils/no-paging.toml

//! `__cpuid_count` answers `cpuid` from the table of the CPU that KMiri
//! models: vendor `KMiriMachine`, highest basic leaf 0x15, the APIC ID of the
//! CPU asking, the x86-64 baseline features, long mode, no hypervisor, and
//! zeros for other leaves.

use std::arch::x86_64::__cpuid_count;

fn cpuid(leaf: u32) -> [u32; 4] {
    let r = __cpuid_count(leaf, 0);
    [r.eax, r.ebx, r.ecx, r.edx]
}

fn main() {
    let [max, ebx, ecx, edx] = cpuid(0);
    assert_eq!(max, 0x15);
    let vendor: Vec<u8> = [ebx, edx, ecx].iter().flat_map(|r| r.to_le_bytes()).collect();
    assert_eq!(vendor, b"KMiriMachine");

    let [_, ebx, ecx, edx] = cpuid(1);
    assert_eq!(ebx >> 24, 0, "APIC ID of CPU 0");
    assert_eq!(ecx & 1 << 31, 0, "no hypervisor");
    assert_eq!(edx & 1 << 5, 1 << 5, "MSRs (cpu-reg-file)");
    assert_eq!(edx & 1 << 26, 1 << 26, "SSE2");

    assert_eq!(cpuid(0x4000_0000), [0; 4], "no hypervisor leaves");
    assert_eq!(cpuid(0x8000_0000)[0], 0x8000_0001);
    assert_eq!(cpuid(0x8000_0001)[3], 1 << 20 | 1 << 29, "NX and long mode");
}
