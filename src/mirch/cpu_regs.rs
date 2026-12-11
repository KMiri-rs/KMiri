//! The registers of KMiri's x86 CPUs that are not memory and not the
//! interrupt flag (`kern_miri_cpu_reg_read`, `kern_miri_cpu_reg_write`).
//!
//! An x86 kernel configures its CPU through registers that only special
//! instructions reach: model-specific registers (`rdmsr`/`wrmsr`), the
//! control registers (`mov crN`), XCR0 (`xgetbv`/`xsetbv`), the descriptor
//! table registers (`lgdt`/`lidt`/`sgdt`/`sidt`), the segment selectors and the
//! task register (`mov sreg`, `ltr`, `str`) and the debug registers
//! (`mov drN`). KMiri interprets the kernel rather than running it on a CPU,
//! so each of its CPUs keeps these registers as a file of 64-bit values: a
//! write stores a value and a read returns the last one stored, or the
//! register's value at kernel entry. The values have no further effect in
//! KMiri, which does not model segmentation, descriptor tables, the debug
//! hardware or the features MSRs switch on. CR3 is the root of the page table
//! (`kern_miri_set_root_page_table`) and is not in the file.
//!
//! A register's value at kernel entry is the one `[[cpu_reg]]` in `kmiri.toml`
//! gives (what the kernel's boot code, which KMiri does not run, leaves), or
//! else its value at hardware reset, as far as KMiri knows it, or else 0.

use crate::mirch::{CpuRegKind, KMiriConfigToml};

/// `IA32_APIC_BASE`.
const IA32_APIC_BASE: u32 = 0x1b;

/// The value of a register of `cpu` that has not been written yet.
pub fn cpu_reg_reset(
    toml: Option<&KMiriConfigToml>,
    kind: CpuRegKind,
    index: u32,
    cpu: usize,
) -> u64 {
    if let Some(reg) = toml
        .and_then(|toml| toml.cpu_regs().iter().find(|r| r.kind == kind && r.index == index))
    {
        return reg.value;
    }
    match (kind, index) {
        // The xAPIC at its default base, enabled; the BSP flag on CPU 0.
        (CpuRegKind::Msr, IA32_APIC_BASE) =>
            0xfee0_0000 | 1 << 11 | if cpu == 0 { 1 << 8 } else { 0 },
        // XCR0: x87 state is always enabled.
        (CpuRegKind::Xcr, 0) => 1,
        _ => 0,
    }
}
