//@compile-flags: -Zkmiri-toml=dev/test_utils/cpu-reg.toml

//! The registers that an x86 kernel reaches with special instructions (`rdmsr`,
//! `mov crN`, `xgetbv`, `sgdt`, `mov sreg`, `mov drN`, ...) are a file of 64-bit
//! values on each CPU: `kern_miri_cpu_reg_write` stores a value and
//! `kern_miri_cpu_reg_read` returns the last one stored. A register that was
//! not written yet has the value `[[cpu_reg]]` gives it for kernel entry, or
//! else its value at reset as far as KMiri knows it (`IA32_APIC_BASE`, `XCR0`),
//! or else 0. `cpuid` reports that there are MSRs.

#[path = "../../../dev/test_utils/smp.rs"]
mod smp;

use std::hint::spin_loop;
use std::sync::atomic::{AtomicBool, Ordering};

unsafe extern "Rust" {
    fn kern_miri_cpu_reg_read(kind: u32, index: u32) -> u64;
    fn kern_miri_cpu_reg_write(kind: u32, index: u32, value: u64);
    fn kern_miri_cpuid(leaf: u32, subleaf: u32, regs: *mut [u32; 4]);
}

const MSR: u32 = 0;
const CR: u32 = 1;
const XCR: u32 = 2;
const DTR: u32 = 3;
const SEL: u32 = 4;
const DR: u32 = 5;

const IA32_APIC_BASE: u32 = 0x1b;
const IA32_EFER: u32 = 0xc000_0080;
const IA32_FS_BASE: u32 = 0xc000_0100;

fn read(kind: u32, index: u32) -> u64 {
    unsafe { kern_miri_cpu_reg_read(kind, index) }
}

fn write(kind: u32, index: u32, value: u64) {
    unsafe { kern_miri_cpu_reg_write(kind, index, value) }
}

static DONE: AtomicBool = AtomicBool::new(false);

fn second_cpu(_: usize) {
    // Each CPU has its own file: what CPU 0 wrote is not here.
    assert_eq!(read(MSR, IA32_FS_BASE), 0);
    assert_eq!(read(CR, 0), 0x8005_0033, "`[[cpu_reg]]` is for every CPU");
    assert_eq!(read(MSR, IA32_APIC_BASE), 0xfee0_0800, "enabled, not the BSP");
    write(MSR, IA32_FS_BASE, 2);
    DONE.store(true, Ordering::Release);
}

fn main() {
    let mut regs = [0; 4];
    unsafe { kern_miri_cpuid(1, 0, &mut regs) };
    assert_eq!(regs[3] & 1 << 5, 1 << 5, "MSRs");

    // At kernel entry: from `[[cpu_reg]]`, from reset, or 0.
    assert_eq!(read(CR, 0), 0x8005_0033);
    assert_eq!(read(MSR, IA32_EFER), 0xd01);
    assert_eq!(read(MSR, IA32_APIC_BASE), 0xfee0_0900, "at the default base, enabled, the BSP");
    assert_eq!(read(XCR, 0), 1, "x87 state");
    for (kind, index) in [(CR, 4), (MSR, IA32_FS_BASE), (DTR, 0), (SEL, 1), (DR, 7)] {
        assert_eq!(read(kind, index), 0);
    }

    // A write is read back, and touches no other register.
    write(MSR, IA32_FS_BASE, 0xffff_8000_1234_5000);
    write(CR, 4, 0x620);
    write(CR, 0, 0x8005_003b);
    write(DTR, 1, 0x7f);
    write(SEL, 6, 0x28);
    assert_eq!(read(MSR, IA32_FS_BASE), 0xffff_8000_1234_5000);
    assert_eq!(read(CR, 4), 0x620);
    assert_eq!(read(CR, 0), 0x8005_003b);
    assert_eq!((read(DTR, 0), read(DTR, 1)), (0, 0x7f));
    assert_eq!((read(SEL, 6), read(SEL, 7)), (0x28, 0));
    assert_eq!(read(MSR, IA32_EFER), 0xd01);

    smp::start(1, second_cpu, 0);
    while !DONE.load(Ordering::Acquire) {
        spin_loop();
    }
    assert_eq!(read(MSR, IA32_FS_BASE), 0xffff_8000_1234_5000);
}
