//@compile-flags: -Zkmiri-toml=dev/test_utils/no-paging.toml
//! x86 `rdtsc` reads the machine clock, which ticks once per basic block when
//! there is no CLINT, and `rdrand` returns values of Miri's random number
//! generator and always succeeds. The CPUID table reports both, and the TSC
//! frequency in leaf 0x15. The CPU has RDRAND whether or not the program is
//! compiled with it.

use std::arch::x86_64::{_rdrand16_step, _rdrand32_step, _rdrand64_step, _rdtsc};

unsafe extern "Rust" {
    fn kern_miri_cpuid(leaf: u32, subleaf: u32, regs: *mut [u32; 4]);
}

fn cpuid(leaf: u32) -> [u32; 4] {
    let mut regs = [0; 4];
    unsafe { kern_miri_cpuid(leaf, 0, &mut regs) };
    regs
}

fn main() {
    let [_, _, ecx, edx] = cpuid(1);
    assert_eq!(edx & 1 << 4, 1 << 4, "TSC");
    assert_eq!(ecx & 1 << 30, 1 << 30, "RDRAND");
    let [denominator, numerator, crystal, _] = cpuid(0x15);
    assert_eq!(u64::from(crystal) * u64::from(numerator) / u64::from(denominator), 1_000_000_000);

    let start = unsafe { _rdtsc() };
    let mut sum = 0u64;
    for i in 0..100 {
        sum = std::hint::black_box(sum + i);
    }
    let end = unsafe { _rdtsc() };
    assert!(end >= start + 100, "the loop takes at least a basic block per round");

    let mut values = Vec::new();
    for _ in 0..4 {
        let mut value = 0u64;
        assert_eq!(unsafe { _rdrand64_step(&mut value) }, 1);
        values.push(value);
    }
    values.sort();
    values.dedup();
    assert!(values.len() > 1, "random values differ");
    let mut value32 = 0u32;
    assert_eq!(unsafe { _rdrand32_step(&mut value32) }, 1);
    let mut value16 = 0u16;
    assert_eq!(unsafe { _rdrand16_step(&mut value16) }, 1);
}
