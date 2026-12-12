//@compile-flags: -Zkmiri-toml=dev/test_utils/cpuid-no-tsc-frequency.toml

//! With `tsc_frequency = false` in `[cpuid]`, leaf 0x15 reads as zeros: the
//! CPU does not enumerate the TSC frequency. The other leaves are unchanged.

unsafe extern "Rust" {
    fn kern_miri_cpuid(leaf: u32, subleaf: u32, regs: *mut [u32; 4]);
}

fn cpuid(leaf: u32) -> [u32; 4] {
    let mut regs = [0u32; 4];
    unsafe { kern_miri_cpuid(leaf, 0, &mut regs) };
    regs
}

fn main() {
    assert_eq!(cpuid(0)[0], 0x15);
    assert_eq!(cpuid(0x15), [0; 4]);
    assert_ne!(cpuid(1)[3] & 1 << 4, 0, "the CPU has a TSC");
}
