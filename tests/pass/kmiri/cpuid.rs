//! `kern_miri_cpuid` answers `cpuid` from the table of the CPU that KMiri
//! models: vendor `KMiriMachine`, highest basic leaf 0x15, the APIC ID of the
//! CPU asking, the x86-64 baseline features, long mode, no hypervisor, and
//! zeros for other leaves.

unsafe extern "Rust" {
    fn kern_miri_cpuid(leaf: u32, subleaf: u32, regs: *mut [u32; 4]);
}

fn cpuid(leaf: u32) -> [u32; 4] {
    let mut regs = [0xdead_beef; 4];
    unsafe { kern_miri_cpuid(leaf, 0, &mut regs) };
    regs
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
