//! The CPUID of KMiri's x86 CPUs (`kern_miri_cpuid`).
//!
//! An x86 kernel learns from the `cpuid` instruction what its CPU is and
//! which features it has. KMiri interprets the kernel rather than running it
//! on a CPU, so it answers `cpuid` from this table, which describes the CPU
//! that KMiri models, as the ACPI tables (`acpi.rs`) describe its machine:
//!
//! - leaf 0: the highest basic leaf (0x15) and the vendor `KMiriMachine`;
//! - leaf 1: family, model and stepping 0; the initial APIC ID of the CPU
//!   asking (KMiri's CPU numbers are the APIC IDs, as in the MADT); and the
//!   features of the x86-64 baseline that KMiri's interpretation provides:
//!   FPU, PSE, PAE, CX8, APIC, PGE, CMOV, MMX, FXSR, SSE and SSE2; with TSC
//!   (`rdtsc`, which reads the machine clock), RDRAND (`rdrand`, from
//!   Miri's random number generator) and MSR (`rdmsr`/`wrmsr`, a register file,
//!   `mirch/cpu_regs.rs`). It has no XSAVE or x2APIC, which
//!   KMiri does not model, and the hypervisor bit is clear: no hypervisor
//!   runs the CPU. With `hypervisor = true` in `[cpuid]` the bit is set, as
//!   on QEMU, where the CPU property `hypervisor` is on by default;
//! - leaf 0x15: the TSC frequency, [`TSC_HZ`], as a crystal clock of that
//!   frequency with a TSC/crystal ratio of 1/1. With `tsc_frequency = false`
//!   in `[cpuid]` of the KMiri config the leaf reads as zeros, as on a CPU
//!   that does not enumerate the frequency (QEMU's default CPU models, whose
//!   highest leaf is below 0x15, do not): a kernel then measures the TSC
//!   against a timer;
//! - leaf 0x8000_0000: the highest extended leaf (0x8000_0001);
//! - leaf 0x8000_0001: NX and long mode;
//! - every other leaf up to 0x15 reads as zeros: it has nothing the kernel
//!   needs to know;
//! - leaf 0x4000_0000, with `hypervisor = true`: the highest hypervisor leaf
//!   (0x4000_0001) and the signature `TCGTCGTCGTCG` of QEMU's TCG, in EBX,
//!   ECX and EDX. KMiri's machine is the one QEMU emulates (its devices
//!   follow QEMU's), and a kernel looks for the signature before it uses a
//!   device that only QEMU has (Asterinas for `isa-debug-exit`). Leaf
//!   0x4000_0001 reads as zeros, as on TCG: no KVM feature;
//! - every other leaf, including the hypervisor leaves 0x4000_0000 and up
//!   without `hypervisor`, reads as zeros, as on AMD CPUs past the highest
//!   leaf.

use serde::Deserialize;

/// `[cpuid]` in the KMiri config.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CpuidConfigToml {
    /// Whether leaf 0x15 gives the TSC frequency (the default).
    #[serde(default = "default_tsc_frequency")]
    pub tsc_frequency: bool,
    /// Whether the CPU reports that a hypervisor runs it, QEMU's TCG. Off by
    /// default.
    #[serde(default)]
    pub hypervisor: bool,
}

fn default_tsc_frequency() -> bool {
    true
}

impl Default for CpuidConfigToml {
    fn default() -> Self {
        CpuidConfigToml { tsc_frequency: true, hypervisor: false }
    }
}

/// The vendor string, as the CPU returns it in EBX, EDX and ECX.
const VENDOR: &[u8; 12] = b"KMiriMachine";

/// The hypervisor signature of QEMU's TCG, as the CPU returns it in EBX, ECX
/// and EDX of leaf 0x4000_0000.
const HYPERVISOR: &[u8; 12] = b"TCGTCGTCGTCG";

/// The hypervisor bit, in ECX of leaf 1.
const LEAF1_ECX_HYPERVISOR: u32 = 1 << 31;

/// The frequency of the TSC. On x86 the machine clock (`mirch/clock.rs`)
/// ticks once per basic block, as there is no CLINT, and the TSC counts its
/// ticks: a basic block takes a nanosecond.
pub const TSC_HZ: u32 = 1_000_000_000;

/// The target features that the CPU has beyond those of the x86-64 baseline,
/// as its CPUID reports them. A kernel may call a function that needs one of
/// them even if it is not compiled with it, as on hardware, typically after it
/// found the feature through `cpuid`.
pub const TARGET_FEATURES: &[&str] = &["rdrand"];

/// The highest basic leaf: the TSC leaf.
const MAX_LEAF: u32 = 0x15;

const LEAF1_ECX: u32 = 1 << 30; // RDRAND

const LEAF1_EDX: u32 = 1 << 0 // FPU
    | 1 << 3 // PSE
    | 1 << 4 // TSC
    | 1 << 5 // MSR
    | 1 << 6 // PAE
    | 1 << 8 // CX8
    | 1 << 9 // APIC
    | 1 << 13 // PGE
    | 1 << 15 // CMOV
    | 1 << 23 // MMX
    | 1 << 24 // FXSR
    | 1 << 25 // SSE
    | 1 << 26; // SSE2

/// EDX of leaf 0x8000_0001: NX (the execute-disable bit of page table
/// entries) and LM (long mode).
const EXT1_EDX: u32 = 1 << 20 | 1 << 29;

/// EAX, EBX, ECX and EDX of `cpuid` with `leaf` and `subleaf` on CPU `cpu`
/// of a machine with `config`.
pub fn cpuid(leaf: u32, _subleaf: u32, cpu: usize, config: &CpuidConfigToml) -> [u32; 4] {
    let vendor = |at: usize| u32::from_le_bytes(VENDOR[at..at + 4].try_into().unwrap());
    match leaf {
        0 => [MAX_LEAF, vendor(0), vendor(8), vendor(4)],
        1 => {
            let apic_id = u32::from(u8::try_from(cpu).expect("an xAPIC ID is 8 bits"));
            let hypervisor = if config.hypervisor { LEAF1_ECX_HYPERVISOR } else { 0 };
            [0, apic_id << 24, LEAF1_ECX | hypervisor, LEAF1_EDX]
        }
        0x4000_0000 if config.hypervisor => {
            let signature =
                |at: usize| u32::from_le_bytes(HYPERVISOR[at..at + 4].try_into().unwrap());
            [0x4000_0001, signature(0), signature(4), signature(8)]
        }
        0x15 if config.tsc_frequency => [1, 1, TSC_HZ, 0],
        0x8000_0000 => [0x8000_0001, 0, 0, 0],
        0x8000_0001 => [0, 0, 0, EXT1_EDX],
        _ => [0; 4],
    }
}
