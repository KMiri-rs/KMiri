use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::Deserialize;

use super::clint::{CLINT_WINDOW, ClintConfigToml};
use super::config::{PhysConfig, page_size};
use super::pci::{PCI_MAX_BUSES, PCI_MEM32_PER_DEVICE, PCI_MEM64_PER_DEVICE, PciConfigToml};
use super::pflash_cfi01::PflashCfi01ConfigToml;
use super::virtio_console::{VIRTIO_CONSOLE_MAX_INPUT, VirtioConsoleConfigToml};
use super::virtio_net::{VirtioNetConfigToml, parse_mac};
use super::virtio_pci::{
    MAX_VECTORS, VirtioBlkPciConfigToml, VirtioConsolePciConfigToml, VirtioKeyboardPciConfigToml,
    VirtioNetPciConfigToml, VirtioRngPciConfigToml,
};
use super::acpi::{ACPI_BLOCK_SIZE, AcpiConfigToml};
use super::ioapic::{IOAPIC_NUM_PINS, IOAPIC_WINDOW, IoApicConfigToml};
use super::plic::{PLIC_MAX_SOURCES, PLIC_WINDOW, PlicConfigToml};
use super::hpet::{HPET_MAX_TIMERS, HPET_WINDOW, HpetConfigToml};
use super::i8042::{I8042_NUM_IRQS, I8042ConfigToml};
use super::pit::PitConfigToml;
use super::isa_debug_exit::IsaDebugExitConfigToml;
use super::mc146818::{RTC_MAX_BASE, RtcConfigToml};
use super::cpuid::CpuidConfigToml;
use super::lapic::{LAPIC_WINDOW, LapicConfigToml};
use super::uart16550::Uart16550ConfigToml;
use super::virtio_blk::VirtioBlkConfigToml;
use super::virtio_mmio::VIRTIO_MMIO_WINDOW;
use super::virtio_mmio_empty::{VIRTIO_MMIO_EMPTY_WINDOW, VirtioMmioEmptyConfigToml};
use super::virtio_gpu::VirtioGpuConfigToml;
use super::virtio_input::{VirtioKeyboardConfigToml, VirtioKeyboardInputToml, key_code};
use super::virtio_rng::VirtioRngConfigToml;

#[derive(Clone, Debug, Deserialize)]
pub struct KMiriConfigToml {
    #[serde(default = "config_page_table")]
    page_table: bool,
    /// Whether the kernel image lies in the linear mapping of physical memory
    /// (its virtual address is the linear mapping base plus its physical one),
    /// as with DragonOS, rather than at `0xffff_ffff_8000_0000`.
    #[serde(default)]
    kernel_code_in_linear_map: bool,
    /// The upper limit of physical memory for the kernel.
    total_mem_size: u64,
    /// The upper limit of a spawned non-main thread.
    #[serde(default = "config_stack_mem_size")]
    stack_mem_size: u64,
    /// The size of the CPU-local section, in bytes: a multiple of the page size.
    /// The kernel code section grows with it, so the kernel stack section keeps its size.
    #[serde(default)]
    cpu_local_size: Option<u64>,
    /// Linker-script / `extern` symbols that should keep a fixed address.
    /// Unknown `extern fn` symbols are rejected unless listed here (KMiri#76).
    /// The value is a physical address.
    #[serde(default)]
    layout: BTreeMap<String, u64>,
    /// Link sections that a linker script collects into one array between a
    /// start and an end symbol (`MiriMachine::init_link_section_arrays`).
    #[serde(default)]
    link_section: Vec<LinkSectionToml>,
    #[serde(default)]
    kalloc: Vec<KAlloc>,
    /// Memory that an allocator of the kernel manages; the kernel announces the
    /// objects it hands out (`alloc_addresses/kernel_object.rs`).
    #[serde(default)]
    pool: Vec<PoolToml>,
    /// Symbols defined in user code that should take precedence over built-in shims.
    /// This is useful when you have your own implementation of standard library functions
    /// (like `strlen`, `memcpy`, etc.) and want Miri to use them instead of reporting
    /// a symbol clash error as in <https://github.com/KMiri-rs/KMiri/issues/171>.
    ///
    /// Example:
    /// ```toml
    /// [user_preferred_symbol]
    /// strlen = true
    /// memcpy = true
    /// ```
    #[serde(default)]
    user_preferred_symbol: BTreeMap<String, bool>,
    /// Configuration for KMiri's optional interrupt model.
    #[serde(default)]
    irq: IrqConfigToml,
    /// Configuration for the simulated CPUs.
    #[serde(default)]
    smp: SmpConfigToml,
    /// A virtio block device on the MMIO transport (`virtio_blk.rs`).
    #[serde(default)]
    virtio_blk: Option<VirtioBlkConfigToml>,
    /// 16550-compatible UARTs (`uart16550.rs`).
    #[serde(default)]
    uart16550: Vec<Uart16550ConfigToml>,
    /// A core-local interruptor: per-CPU timer and software interrupts
    /// (`clint.rs`).
    #[serde(default)]
    clint: Option<ClintConfigToml>,
    /// A platform-level interrupt controller: the external interrupt of CPU 0
    /// (`plic.rs`).
    #[serde(default)]
    plic: Option<PlicConfigToml>,
    /// An I/O APIC: the device lines' pins, routed to vectors of CPUs
    /// (`ioapic.rs`).
    #[serde(default)]
    ioapic: Option<IoApicConfigToml>,
    /// The local APICs of the CPUs, in xAPIC mode (`lapic.rs`).
    #[serde(default)]
    lapic: Option<LapicConfigToml>,
    /// The high precision event timer (`hpet.rs`).
    #[serde(default)]
    hpet: Option<HpetConfigToml>,
    /// The i8042 keyboard controller (`i8042.rs`).
    #[serde(default)]
    i8042: Option<I8042ConfigToml>,
    /// The programmable interval timer (`pit.rs`).
    #[serde(default)]
    pit: Option<PitConfigToml>,
    /// The real-time clock and CMOS memory (`mc146818.rs`).
    #[serde(default)]
    rtc: Option<RtcConfigToml>,
    /// QEMU's device that ends the run with a status the kernel writes
    /// (`isa_debug_exit.rs`).
    #[serde(default)]
    isa_debug_exit: Option<IsaDebugExitConfigToml>,
    /// What the CPUID of the x86 CPUs reports (`cpuid.rs`).
    #[serde(default)]
    cpuid: CpuidConfigToml,
    /// The ACPI tables of the machine (`acpi.rs`).
    #[serde(default)]
    acpi: Option<AcpiConfigToml>,
    /// A TLB for every CPU (`tlb.rs`).
    #[serde(default)]
    tlb: Option<super::TlbConfigToml>,
    /// VirtIO MMIO transports without a device (`virtio_mmio_empty.rs`).
    #[serde(default)]
    virtio_mmio_empty: Vec<VirtioMmioEmptyConfigToml>,
    /// Virtio entropy devices on the MMIO transport (`virtio_rng.rs`).
    #[serde(default)]
    virtio_rng: Vec<VirtioRngConfigToml>,
    /// Virtio consoles on the MMIO transport (`virtio_console.rs`).
    #[serde(default)]
    virtio_console: Vec<VirtioConsoleConfigToml>,
    /// Virtio network devices on the MMIO transport (`virtio_net.rs`).
    #[serde(default)]
    virtio_net: Vec<VirtioNetConfigToml>,
    /// Virtio GPUs on the MMIO transport (`virtio_gpu.rs`).
    #[serde(default)]
    virtio_gpu: Vec<VirtioGpuConfigToml>,
    /// Virtio keyboards on the MMIO transport (`virtio_input.rs`).
    #[serde(default)]
    virtio_keyboard: Vec<VirtioKeyboardConfigToml>,
    /// CFI flashes with the Intel command set (`pflash_cfi01.rs`).
    #[serde(default)]
    pflash_cfi01: Vec<PflashCfi01ConfigToml>,
    /// A PCI host bridge and bus 0 (`pci.rs`).
    #[serde(default)]
    pci: Option<PciConfigToml>,
    /// Virtio entropy devices on the PCI transport (`virtio_pci.rs`).
    #[serde(default)]
    virtio_rng_pci: Vec<VirtioRngPciConfigToml>,
    /// Virtio block devices on the PCI transport (`virtio_pci.rs`).
    #[serde(default)]
    virtio_blk_pci: Vec<VirtioBlkPciConfigToml>,
    /// Virtio consoles on the PCI transport (`virtio_pci.rs`).
    #[serde(default)]
    virtio_console_pci: Vec<VirtioConsolePciConfigToml>,
    /// Virtio network devices on the PCI transport (`virtio_pci.rs`).
    #[serde(default)]
    virtio_net_pci: Vec<VirtioNetPciConfigToml>,
    /// Virtio keyboards on the PCI transport (`virtio_pci.rs`).
    #[serde(default)]
    virtio_keyboard_pci: Vec<VirtioKeyboardPciConfigToml>,
    /// Optional firmware memory map entries (`[[memory_map]]`).
    /// Ranges omitted below `total_mem_size` are non-RAM holes.
    /// When omitted, KMiri uses a default map with a firmware hole and a reserved
    /// region above the kernel image when `total_mem_size` is large enough.
    #[serde(default)]
    memory_map: Vec<MemoryMapEntry>,
    /// An initial RAM disk, as a boot loader hands it to the kernel
    /// (`kern_miri_initrd`).
    #[serde(default)]
    initrd: Option<InitrdToml>,
    /// The kernel command line, as a boot loader hands it to the kernel
    /// (QEMU's `-append`; `kern_miri_cmdline`).
    #[serde(default)]
    cmdline: Option<String>,
    /// The user program, as a script of system calls
    /// (`shims/kmiri_user.rs`).
    #[serde(default)]
    user: Option<UserToml>,
    /// The values the CPU registers have at kernel entry (`mirch/cpu_regs.rs`).
    #[serde(default)]
    cpu_reg: Vec<CpuRegToml>,
}

/// A class of the CPU registers of `mirch/cpu_regs.rs`; its number is the
/// `kind` argument of `kern_miri_cpu_reg_read`/`kern_miri_cpu_reg_write`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CpuRegKind {
    /// 0: a model-specific register; the index is its number.
    Msr,
    /// 1: control register CR`index` (not CR3).
    Cr,
    /// 2: extended control register XCR`index`.
    Xcr,
    /// 3: the descriptor table registers: 0/1 the GDTR base/limit, 2/3 the
    /// IDTR base/limit.
    Dtr,
    /// 4: the selectors: 0 ES, 1 CS, 2 SS, 3 DS, 4 FS, 5 GS, 6 TR, 7 LDTR.
    Sel,
    /// 5: debug register DR`index`.
    Dr,
}

impl CpuRegKind {
    pub fn from_number(n: u32) -> Option<Self> {
        Some(match n {
            0 => Self::Msr,
            1 => Self::Cr,
            2 => Self::Xcr,
            3 => Self::Dtr,
            4 => Self::Sel,
            5 => Self::Dr,
            _ => return None,
        })
    }
}

/// `[[cpu_reg]]`: the value of a CPU register at kernel entry, on every CPU.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CpuRegToml {
    pub kind: CpuRegKind,
    pub index: u32,
    pub value: u64,
}

/// `[initrd]`: a file that the boot loader puts in memory for the kernel.
#[derive(Clone, Debug, Deserialize)]
pub struct InitrdToml {
    /// The file. A relative path is taken from the directory of the
    /// configuration file.
    pub file: String,
    /// Where it lies: page-aligned, in reserved memory of the memory map.
    /// By default, at the end of the first reserved region it fits in.
    #[serde(default)]
    pub base_addr: Option<u64>,
    #[serde(skip)]
    pub contents: Vec<u8>,
}

/// `[user]`: the user programs (`shims/kmiri_user.rs`). The steps of one
/// program are inline as `[[user.step]]` (with `[[user.child]]` for the steps
/// of the processes and threads it creates, `[[user.handler]]` for those of
/// its signal handlers), or in the file `program`; several programs are a list
/// of files.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserToml {
    /// The file of the user program: its steps as `[[step]]` tables, and
    /// those of the processes it forks as `[[child]]` tables. A list of files
    /// is several programs. An entry of the list is a path, or
    /// `{ file = "<path>", entry = <address> }` for the program that the
    /// kernel starts at that address, the entry point of its binary. The
    /// programs without an `entry` are started in the order of the list: the
    /// n-th one the kernel starts is the n-th of them. A relative path is
    /// taken from the directory of the configuration file.
    #[serde(default)]
    program: Option<UserProgramFiles>,
    #[serde(default)]
    step: Vec<UserStepToml>,
    #[serde(default)]
    child: Vec<UserChildToml>,
    #[serde(default)]
    handler: Vec<UserChildToml>,
    /// The programs, read when the configuration is loaded.
    #[serde(skip)]
    pub programs: Vec<UserProgramToml>,
}

/// `[user] program`: one file, or a list of files.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum UserProgramFiles {
    One(String),
    Many(Vec<UserProgramFile>),
}

/// A file of `[user] program`, maybe with the entry point of its binary.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum UserProgramFile {
    Path(String),
    At(UserProgramAt),
}

/// `{ file = "<path>", entry = <address> }` in `[user] program`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UserProgramAt {
    file: String,
    entry: u64,
}

/// One user program: `[[step]]` tables, a `[[child]]` table for each kind of
/// process or thread it creates, and a `[[handler]]` table for each of its
/// signal handlers.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserProgramToml {
    #[serde(default)]
    pub step: Vec<UserStepToml>,
    #[serde(default)]
    pub child: Vec<UserChildToml>,
    #[serde(default)]
    pub handler: Vec<UserChildToml>,
    /// Where the kernel starts the program (`[user] program`), if the config
    /// tells.
    #[serde(skip)]
    pub entry: Option<u64>,
}

/// `[[child]]`: what a forked process (or a new thread) does from where the
/// fork returns 0 in it, as `[[child.step]]` tables. The step that forks names
/// it (`child`). `[[handler]]` is the same for a function that the kernel
/// calls in the program, a signal handler: a step names its address
/// (`@name`), and the kernel calls it there.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserChildToml {
    pub name: String,
    #[serde(default)]
    pub step: Vec<UserStepToml>,
}

impl UserProgramToml {
    /// The number of lists of steps: the program itself, its `[[child]]`
    /// tables and its `[[handler]]` tables.
    pub fn lists(&self) -> usize {
        1 + self.child.len() + self.handler.len()
    }

    /// The steps of list `list`: 0 is the program itself, `n + 1` its n-th
    /// `[[child]]`, and after those its `[[handler]]` tables.
    pub fn steps(&self, list: usize) -> &[UserStepToml] {
        match list.checked_sub(1) {
            None => &self.step,
            Some(n) if n < self.child.len() => &self.child[n].step,
            Some(n) => &self.handler[n - self.child.len()].step,
        }
    }

    /// The name of list `list` (not the program itself).
    pub fn list_name(&self, list: usize) -> &str {
        let n = list - 1;
        if n < self.child.len() {
            &self.child[n].name
        } else {
            &self.handler[n - self.child.len()].name
        }
    }

    /// The number of the list of the `[[child]]` called `name`.
    pub fn child_list(&self, name: &str) -> Option<usize> {
        self.child.iter().position(|child| child.name == name).map(|n| n + 1)
    }

    /// The number of the list of the n-th `[[handler]]`.
    pub fn handler_list(&self, n: usize) -> usize {
        1 + self.child.len() + n
    }

    /// The step of `list` with the label `label`.
    pub fn label(&self, list: usize, label: &str) -> Option<usize> {
        self.steps(list).iter().position(|step| step.label.as_deref() == Some(label))
    }

    /// Every `child` of a step names one `[[child]]`, every `else` and `then`
    /// a label of its list, and no two lists or labels of a list have a name.
    fn check(&self) -> Result<(), String> {
        let names: Vec<&str> =
            self.child.iter().chain(&self.handler).map(|list| list.name.as_str()).collect();
        for (n, name) in names.iter().enumerate() {
            if names[..n].contains(name) {
                return Err(format!("two `[[child]]` or `[[handler]]` tables are called `{name}`"));
            }
        }
        for list in 0..self.lists() {
            let steps = self.steps(list);
            let wher = |i: usize| {
                if list == 0 {
                    format!("step {i}")
                } else {
                    format!("`{}` step {i}", self.list_name(list))
                }
            };
            for (i, step) in steps.iter().enumerate() {
                if let Some(name) = &step.child {
                    if step.nr.is_none() {
                        return Err(format!(
                            "{}: `child` belongs to the system call that forks",
                            wher(i)
                        ));
                    }
                    if self.child_list(name).is_none() {
                        return Err(format!(
                            "{}: no `[[child]]` table is called `{name}`",
                            wher(i)
                        ));
                    }
                }
                if let Some(label) = &step.label {
                    if steps[..i].iter().any(|other| other.label.as_ref() == Some(label)) {
                        return Err(format!(
                            "{}: two steps of the list have the label `{label}`",
                            wher(i)
                        ));
                    }
                }
                if step.otherwise.is_some() && step.expect.is_none() && step.check.is_none() {
                    return Err(format!(
                        "{}: `else` belongs to a step that checks something (`expect`, `check`)",
                        wher(i)
                    ));
                }
                for label in step.otherwise.iter().chain(&step.then) {
                    if self.label(list, label).is_none() {
                        return Err(format!(
                            "{}: no step of the list has the label `{label}`",
                            wher(i)
                        ));
                    }
                }
            }
        }
        Ok(())
    }
}

/// Reads the user program in `file` (`[user] program`).
fn load_user_program(file: &Path) -> Result<UserProgramToml, String> {
    let text = fs::read_to_string(file)
        .map_err(|err| format!("failed to read the user program `{}`: {err}", file.display()))?;
    let program: UserProgramToml = basic_toml::from_str(&text)
        .map_err(|err| format!("failed to parse the user program `{}`: {err}", file.display()))?;
    program.check().map_err(|err| format!("the user program `{}`: {err}", file.display()))?;
    Ok(program)
}

/// The `expect` of a `[[user.step]]`: a check of the return value, or a list
/// of checks of the registers the kernel returns in, in order (Tock returns in
/// four).
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum UserExpect {
    One(String),
    Regs(Vec<String>),
}

impl UserExpect {
    pub fn checks(&self) -> &[String] {
        match self {
            UserExpect::One(check) => std::slice::from_ref(check),
            UserExpect::Regs(checks) => checks,
        }
    }
}

/// One `[[user.step]]` (`shims/kmiri_user.rs`).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserStepToml {
    pub nr: Option<u64>,
    #[serde(default)]
    pub args: Vec<String>,
    pub name: Option<String>,
    pub expect: Option<UserExpect>,
    pub write: Option<String>,
    pub check: Option<String>,
    pub data: Option<String>,
    pub hex: Option<String>,
    pub mask: Option<String>,
    pub value: Option<String>,
    pub size: Option<u64>,
    pub load: Option<String>,
    pub run: Option<String>,
    /// The program returns from the function of these steps (a signal
    /// handler), to this address.
    pub ret: Option<String>,
    /// On the system call that forks: the `[[child]]` whose steps the new
    /// process takes.
    pub child: Option<String>,
    /// A name for the step, which `else` and `then` of the list go to.
    pub label: Option<String>,
    /// Where the program goes on when the check of the step (`expect`,
    /// `check`) fails: the program looks at what the kernel returned, and
    /// takes another way. Without it a failed check stops the run.
    #[serde(rename = "else")]
    pub otherwise: Option<String>,
    /// Where the program goes on after the step, instead of the next step.
    pub then: Option<String>,
}

/// Kind of a firmware memory map entry in `kmiri.toml`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MemoryMapKind {
    /// Usable physical RAM.
    Usable,
    /// Firmware-reserved non-RAM region.
    Reserved,
}

impl MemoryMapKind {
    /// ABI code returned by `kern_miri_memory_map_entry`.
    pub const fn as_u32(self) -> u32 {
        match self {
            Self::Usable => 1,
            Self::Reserved => 2,
        }
    }
}

/// One entry in the machine's firmware memory map (`[[memory_map]]` in `kmiri.toml`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub struct MemoryMapEntry {
    pub base: u64,
    pub len: u64,
    pub kind: MemoryMapKind,
}

/// Configuration for the simulated CPUs.
///
/// CPU 0 runs the program's entry point. Every other CPU stays off until the
/// program starts it with `kern_miri_start_cpu`.
#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct SmpConfigToml {
    num_cpus: usize,
    /// Probability that, at the end of a basic block, execution moves to another
    /// running CPU chosen uniformly at random.
    switch_rate: f64,
    /// Seed of the random choices about which CPU runs next.
    seed: u64,
    /// Program points at which execution moves to another running CPU.
    switch: Vec<SmpSwitchToml>,
}

impl Default for SmpConfigToml {
    fn default() -> Self {
        Self { num_cpus: 1, switch_rate: 0.01, seed: 0, switch: Vec::new() }
    }
}

impl SmpConfigToml {
    pub fn num_cpus(&self) -> usize {
        self.num_cpus
    }

    pub fn switch_rate(&self) -> f64 {
        self.switch_rate
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    pub fn switch_points(&self) -> &[SmpSwitchToml] {
        &self.switch
    }
}

/// One program point at which the CPU that reaches it lets another running
/// CPU, chosen at random, take the next steps, as a spin-loop hint does
/// (`[[smp.switch]]`). The point is as for `[[irq.inject]]`: before statement
/// `statement` (the terminator if it equals the statement count) of basic
/// block `block` of a function whose name contains `function` (with `exact`:
/// whose name is `function`), while a function whose name contains `within`,
/// if given, is on the stack. Whether interrupts are enabled plays no part.
/// The switch happens at every reach of the point, or with `occurrence` only
/// at the `occurrence`-th reach; the reaches of all CPUs count. It is
/// independent of `switch_rate`, which can be 0 so that only such points (and
/// the yields of the program) move execution between CPUs.
#[derive(Clone, Debug, Deserialize)]
pub struct SmpSwitchToml {
    pub function: String,
    #[serde(default)]
    pub exact: bool,
    #[serde(default)]
    pub within: Option<String>,
    pub block: u32,
    #[serde(default)]
    pub statement: usize,
    #[serde(default)]
    pub occurrence: Option<u64>,
}

/// What the injection counters of `[irq]` (`tick_interval_basic_blocks`,
/// `inject_at_basic_blocks`, `random_injection_rate`) count.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IrqUnit {
    /// Executed basic blocks: an injected interrupt arrives at the start of a
    /// basic block.
    #[default]
    BasicBlock,
    /// Executed MIR statements and terminators: an injected interrupt arrives
    /// before any statement or terminator, also in the middle of a basic block.
    Statement,
}

/// How a `[[irq.inject]]` entry acts at its program point.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IrqInjectMode {
    /// Raise the vector at the point.
    #[default]
    Raise,
    /// Hold back the interrupts of the vector that the machine raises (an
    /// IPI, a device interrupt) until the point is reached, then deliver them
    /// there; after `max_hold_steps` steps of holding, deliver them anyway.
    Hold,
}

/// One program point at which an interrupt is delivered: before statement
/// `statement` (the terminator if it equals the statement count) of basic
/// block `block` of a function whose name contains `function` (with `exact`:
/// whose name is `function`), the
/// `occurrence`-th time a CPU reaches that point with interrupts enabled and
/// outside any handler, and only while a function whose name contains
/// `within`, if given, is on the stack. Each entry counts the reaches of its
/// point by itself; when two entries at one point are due at the same reach,
/// the first in the config is delivered there and the other at the next reach
/// that counts.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IrqInjectToml {
    /// The vector. Without one the entry raises the timer interrupt, as the
    /// injection counters of `[irq]` do: the CPU's local timer expires at the
    /// point (`MiriMachine::local_timer`).
    #[serde(default)]
    pub vector: Option<u8>,
    pub function: String,
    /// The function's name is `function`, rather than containing it. The
    /// closures of a function have names that start with its name
    /// (`f::{closure#0}`); this tells the function from them.
    #[serde(default)]
    pub exact: bool,
    #[serde(default)]
    pub within: Option<String>,
    pub block: u32,
    #[serde(default)]
    pub statement: usize,
    #[serde(default = "default_occurrence")]
    pub occurrence: u64,
    #[serde(default)]
    pub mode: IrqInjectMode,
    #[serde(default = "default_max_hold_steps")]
    pub max_hold_steps: u64,
}

fn default_occurrence() -> u64 {
    1
}

fn default_max_hold_steps() -> u64 {
    1_000_000
}

/// Configuration for deterministic and randomized interrupt injection.
#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct IrqConfigToml {
    enabled: bool,
    /// Whether the boot CPU starts with interrupts enabled. Hardware leaves
    /// reset with them masked, as CPUs started by `kern_miri_start_cpu`
    /// already do; `true` keeps the earlier behaviour.
    enabled_at_start: bool,
    /// What the three injection counters below count. Each gives the CPU a
    /// timer interrupt: its local timer (of the CLINT or its local APIC)
    /// expires early, with time moving on to when it expires, if it runs and
    /// its interrupt is not masked (`MiriMachine::maybe_queue_timer_irq`).
    /// They start to act on a CPU once it has taken a first interrupt of its
    /// timer: they shorten the wait between two ticks, and leave alone a
    /// timer that the kernel does not use as its tick yet.
    unit: IrqUnit,
    tick_interval_basic_blocks: u64,
    inject_at_basic_blocks: Vec<u64>,
    random_injection_rate: f64,
    /// The vectors a random injection picks from, uniformly. Empty means the
    /// CPU's local timer, which expires early as for the other counters.
    random_vectors: Vec<u8>,
    random_seed: u64,
    /// Interrupts delivered at program points.
    inject: Vec<IrqInjectToml>,
    /// Print every program point reached in a function whose name contains
    /// one of these strings, once per point and interrupt state, for choosing
    /// `[[irq.inject]]` points.
    list_points: Vec<String>,
    trace: bool,
}

impl Default for IrqConfigToml {
    fn default() -> Self {
        Self {
            enabled: false,
            enabled_at_start: true,
            unit: IrqUnit::BasicBlock,
            tick_interval_basic_blocks: 0,
            inject_at_basic_blocks: Vec::new(),
            random_injection_rate: 0.0,
            random_vectors: Vec::new(),
            random_seed: 0,
            inject: Vec::new(),
            list_points: Vec::new(),
            trace: false,
        }
    }
}

impl IrqConfigToml {
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn enabled_at_start(&self) -> bool {
        self.enabled_at_start
    }

    pub fn tick_interval_basic_blocks(&self) -> u64 {
        self.tick_interval_basic_blocks
    }

    pub fn inject_at_basic_blocks(&self) -> &[u64] {
        &self.inject_at_basic_blocks
    }

    pub fn random_injection_rate(&self) -> f64 {
        self.random_injection_rate
    }

    pub fn random_seed(&self) -> u64 {
        self.random_seed
    }

    pub fn unit(&self) -> IrqUnit {
        self.unit
    }

    pub fn random_vectors(&self) -> &[u8] {
        &self.random_vectors
    }

    pub fn inject(&self) -> &[IrqInjectToml] {
        &self.inject
    }

    pub fn list_points(&self) -> &[String] {
        &self.list_points
    }

    pub fn trace(&self) -> bool {
        self.trace
    }
}

impl KMiriConfigToml {
    pub fn new(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path)
            .map_err(|err| format!("failed to read `{}`: {err}", path.display()))?;
        let mut config: Self = basic_toml::from_str(&text)
            .map_err(|err| format!("failed to parse `{}`: {err}", path.display()))?;
        for gpu in &mut config.virtio_gpu {
            if let Some(file) = &mut gpu.screendump {
                *file = path.parent().unwrap_or(Path::new(".")).join(&*file);
            }
        }
        {
            let dir = path.parent().unwrap_or(Path::new("."));
            let invalid = |section: &str, err: String| {
                format!("invalid `{section}` in `{}`: {err}", path.display())
            };
            if let Some(blk) = &mut config.virtio_blk {
                super::virtio_blk::load_disk_image(dir, &blk.file, &mut blk.capacity_sectors, &mut blk.image)
                    .map_err(|err| invalid("[virtio_blk]", err))?;
            }
            for blk in &mut config.virtio_blk_pci {
                super::virtio_blk::load_disk_image(dir, &blk.file, &mut blk.capacity_sectors, &mut blk.image)
                    .map_err(|err| invalid("[[virtio_blk_pci]]", err))?;
            }
        }
        if let Some(user) = &mut config.user {
            let inline = UserProgramToml {
                step: std::mem::take(&mut user.step),
                child: std::mem::take(&mut user.child),
                handler: std::mem::take(&mut user.handler),
                entry: None,
            };
            if let Some(program) = &user.program {
                if !inline.step.is_empty() || !inline.child.is_empty() || !inline.handler.is_empty()
                {
                    return Err(format!(
                        "`[user]` in `{}` has both a `program` and `[[user.step]]`s: the steps are in one place",
                        path.display()
                    ));
                }
                let files = match program {
                    UserProgramFiles::One(file) => vec![UserProgramFile::Path(file.clone())],
                    UserProgramFiles::Many(files) => files.clone(),
                };
                for file in files {
                    let (file, entry) = match file {
                        UserProgramFile::Path(file) => (file, None),
                        UserProgramFile::At(at) => (at.file, Some(at.entry)),
                    };
                    let file = path.parent().unwrap_or(Path::new(".")).join(file);
                    let mut program = load_user_program(&file)?;
                    if entry.is_some() && user.programs.iter().any(|other| other.entry == entry) {
                        return Err(format!(
                            "`[user]` in `{}`: two programs have the entry {:#x}",
                            path.display(),
                            entry.unwrap()
                        ));
                    }
                    program.entry = entry;
                    user.programs.push(program);
                }
            } else if !inline.step.is_empty() {
                inline.check().map_err(|err| format!("`[user]` in `{}`: {err}", path.display()))?;
                user.programs.push(inline);
            }
        }
        if let Some(initrd) = &mut config.initrd {
            let file = path.parent().unwrap_or(Path::new(".")).join(&initrd.file);
            initrd.contents = fs::read(&file).map_err(|err| {
                format!("failed to read `{}` for `[initrd]`: {err}", file.display())
            })?;
        }
        for kalloc in &mut config.kalloc {
            let Some(file) = &kalloc.file else { continue };
            let file = path.parent().unwrap_or(Path::new(".")).join(file);
            kalloc.contents = fs::read(&file).map_err(|err| {
                format!("failed to read `{}` for `[[kalloc]]` `{}`: {err}", file.display(), kalloc.name)
            })?;
            if kalloc.contents.len() > kalloc.size {
                return Err(format!(
                    "`{}` ({} bytes) does not fit in `[[kalloc]]` `{}` ({} bytes)",
                    file.display(),
                    kalloc.contents.len(),
                    kalloc.name,
                    kalloc.size
                ));
            }
        }
        let rate = config.irq.random_injection_rate;
        if !rate.is_finite() || !(0.0..=1.0).contains(&rate) {
            return Err(format!(
                "invalid `[irq].random_injection_rate` in `{}`: expected a value in 0.0..=1.0",
                path.display()
            ));
        }
        for (i, inject) in config.irq.inject.iter().enumerate() {
            if inject.function.is_empty()
                || inject.within.as_ref().is_some_and(|w| w.is_empty())
                || inject.occurrence == 0
                || (inject.mode == IrqInjectMode::Hold && inject.vector.is_none())
            {
                return Err(format!(
                    "invalid `[[irq.inject]]` #{i} in `{}`: `function` and `within` must not be empty, `occurrence` counts from 1, and `mode = \"hold\"` needs a `vector`",
                    path.display()
                ));
            }
        }
        if !config.irq.enabled
            && (!config.irq.inject.is_empty() || !config.irq.random_vectors.is_empty())
        {
            return Err(format!(
                "invalid `[irq]` in `{}`: `inject` and `random_vectors` need `enabled = true`",
                path.display()
            ));
        }
        let rate = config.smp.switch_rate;
        if !rate.is_finite() || !(0.0..=1.0).contains(&rate) {
            return Err(format!(
                "invalid `[smp].switch_rate` in `{}`: expected a value in 0.0..=1.0",
                path.display()
            ));
        }
        if config.smp.switch.iter().any(|point| point.occurrence == Some(0)) {
            return Err(format!(
                "invalid `[[smp.switch]]` in `{}`: `occurrence` counts from 1",
                path.display()
            ));
        }
        if config.smp.num_cpus == 0 {
            return Err(format!(
                "invalid `[smp].num_cpus` in `{}`: expected at least 1",
                path.display()
            ));
        }
        let size = config.cpu_local_size();
        if size == 0 || !size.is_multiple_of(page_size() as u64) {
            return Err(format!(
                "invalid `cpu_local_size` in `{}`: expected a non-zero multiple of {:#x}",
                path.display(),
                page_size()
            ));
        }
        if size != config_cpu_local_size()
            && (size >= config.total_mem_size
                || PhysConfig::kernel_code_size_for(size as usize) as u64 >= config.total_mem_size)
        {
            return Err(format!(
                "invalid `cpu_local_size` in `{}`: the kernel code section would not fit in `total_mem_size`",
                path.display()
            ));
        }
        if let Some(blk) = &config.virtio_blk
            && (!config.page_table
                || blk.mmio_base < config.total_mem_size
                || !blk.mmio_base.is_multiple_of(VIRTIO_MMIO_WINDOW)
                || blk.capacity_sectors.checked_mul(512).is_none_or(|size| size > config.total_mem_size))
        {
            return Err(format!(
                "invalid `[virtio_blk]` in `{}`: the device needs `page_table = true`, `mmio_base` must be outside RAM and aligned to {VIRTIO_MMIO_WINDOW:#x}, and the disk no larger than RAM",
                path.display()
            ));
        }
        if config.uart16550.iter().any(|uart| {
            uart.reg_shift > 8 || uart.base_addr.checked_add(8 << uart.reg_shift).is_none()
        }) {
            return Err(format!(
                "invalid `[[uart16550]]` in `{}`: `reg_shift` must be at most 8 and the register window must fit in the address space",
                path.display()
            ));
        }
        if let Some(clint) = &config.clint
            && (!config.irq.enabled()
                || clint.basic_blocks_per_tick == 0
                || clint.base_addr.checked_add(CLINT_WINDOW).is_none())
        {
            return Err(format!(
                "invalid `[clint]` in `{}`: the CLINT needs `[irq] enabled = true`, `basic_blocks_per_tick` must be at least 1, and the register window must fit in the address space",
                path.display()
            ));
        }
        if let Some(plic) = &config.plic
            && (!config.irq.enabled()
                || plic.num_sources >= PLIC_MAX_SOURCES
                || plic.base_addr.checked_add(PLIC_WINDOW).is_none())
        {
            return Err(format!(
                "invalid `[plic]` in `{}`: the PLIC needs `[irq] enabled = true`, `num_sources` must be below {PLIC_MAX_SOURCES}, and the register window must fit in the address space",
                path.display()
            ));
        }
        if let Some(ioapic) = &config.ioapic {
            // The I/O APIC delivers one interrupt per assertion of a line
            // (`Device::irq_asserts`), which the virtio MMIO transport counts
            // and the 16550 UART does not.
            let lines = config
                .virtio_blk
                .iter()
                .filter_map(|blk| blk.irq)
                .chain(config.virtio_rng.iter().filter_map(|rng| rng.irq))
                .chain(config.virtio_console.iter().filter_map(|console| console.irq))
                .chain(config.virtio_net.iter().filter_map(|net| net.irq))
                .chain(config.virtio_gpu.iter().filter_map(|gpu| gpu.irq))
                .chain(config.virtio_keyboard.iter().filter_map(|keyboard| keyboard.irq));
            if !config.irq.enabled()
                || config.plic.is_some()
                || ioapic.base_addr.checked_add(IOAPIC_WINDOW).is_none()
                || config.uart16550.iter().any(|uart| uart.irq.is_some())
                || lines.into_iter().any(|line| line >= IOAPIC_NUM_PINS)
            {
                return Err(format!(
                    "invalid `[ioapic]` in `{}`: the I/O APIC needs `[irq] enabled = true` and no `[plic]`, the register window must fit in the address space, a device line must be below {IOAPIC_NUM_PINS}, and a `[[uart16550]]` cannot have an `irq` (its assertions are not counted)",
                    path.display()
                ));
            }
        }
        if let Some(hpet) = &config.hpet
            && (!(3..=HPET_MAX_TIMERS).contains(&hpet.timers)
                || hpet.intcap >> IOAPIC_NUM_PINS != 0
                || hpet.base_addr.checked_add(HPET_WINDOW).is_none())
        {
            return Err(format!(
                "invalid `[hpet]` in `{}`: `timers` must be 3 to {HPET_MAX_TIMERS}, `intcap` can only name I/O APIC pins below {IOAPIC_NUM_PINS}, and the register window must fit in the address space",
                path.display()
            ));
        }
        if let Some(exit) = &config.isa_debug_exit
            && (exit.iosize == 0 || u32::from(exit.iobase) + u32::from(exit.iosize) > 0x1_0000)
        {
            return Err(format!(
                "invalid `[isa_debug_exit]` in `{}`: `iosize` ports at `iobase` must be at least one port, below 0x10000",
                path.display()
            ));
        }
        if let Some(rtc) = &config.rtc
            && rtc.base.is_some_and(|base| !(0..=RTC_MAX_BASE).contains(&base))
        {
            return Err(format!(
                "invalid `[rtc]` in `{}`: `base` must be 0 to {RTC_MAX_BASE} seconds since the Unix epoch",
                path.display()
            ));
        }
        if let Some(i8042) = &config.i8042
            && (i8042.kbd_irq >= I8042_NUM_IRQS || i8042.mouse_irq >= I8042_NUM_IRQS)
        {
            return Err(format!(
                "invalid `[i8042]` in `{}`: `kbd_irq` and `mouse_irq` must be ISA interrupt lines, below {I8042_NUM_IRQS}",
                path.display()
            ));
        }
        if let Some(acpi) = &config.acpi
            && (config.ioapic.is_none()
                || acpi.base_addr.is_some_and(|base| base % ACPI_BLOCK_SIZE as u64 != 0))
        {
            return Err(format!(
                "invalid `[acpi]` in `{}`: the MADT describes the `[ioapic]`, which is missing, or `base_addr` is not page-aligned",
                path.display()
            ));
        }
        if config
            .virtio_mmio_empty
            .iter()
            .any(|transport| transport.base_addr.checked_add(VIRTIO_MMIO_EMPTY_WINDOW).is_none())
        {
            return Err(format!(
                "invalid `[[virtio_mmio_empty]]` in `{}`: the register window must fit in the address space",
                path.display()
            ));
        }
        if config
            .virtio_console
            .iter()
            .any(|console| console.base_addr.checked_add(VIRTIO_MMIO_WINDOW).is_none())
            || config
                .virtio_console
                .iter()
                .map(|console| &console.input)
                .chain(config.virtio_console_pci.iter().map(|console| &console.input))
                .any(|input| input.len() > VIRTIO_CONSOLE_MAX_INPUT)
        {
            return Err(format!(
                "invalid `[[virtio_console]]` or `[[virtio_console_pci]]` in `{}`: the register window must fit in the address space, and `input` holds at most {VIRTIO_CONSOLE_MAX_INPUT} bytes",
                path.display()
            ));
        }
        if config.virtio_net.iter().any(|net| net.base_addr.checked_add(VIRTIO_MMIO_WINDOW).is_none())
            || config
                .virtio_net
                .iter()
                .map(|net| &net.mac)
                .chain(config.virtio_net_pci.iter().map(|net| &net.mac))
                .any(|mac| parse_mac(mac).is_none())
        {
            return Err(format!(
                "invalid `[[virtio_net]]` or `[[virtio_net_pci]]` in `{}`: the register window must fit in the address space, and `mac` is six bytes as `52:54:00:12:34:56`",
                path.display()
            ));
        }
        if config
            .virtio_rng
            .iter()
            .any(|rng| rng.base_addr.checked_add(VIRTIO_MMIO_WINDOW).is_none())
        {
            return Err(format!(
                "invalid `[[virtio_rng]]` in `{}`: the register window must fit in the address space",
                path.display()
            ));
        }
        if config
            .virtio_keyboard
            .iter()
            .any(|keyboard| keyboard.base_addr.checked_add(VIRTIO_MMIO_WINDOW).is_none())
            || config
                .virtio_keyboard
                .iter()
                .flat_map(|keyboard| &keyboard.input)
                .chain(config.virtio_keyboard_pci.iter().flat_map(|keyboard| &keyboard.input))
                .any(|input: &VirtioKeyboardInputToml| key_code(&input.key).is_none())
        {
            return Err(format!(
                "invalid `[[virtio_keyboard]]` or `[[virtio_keyboard_pci]]` in `{}`: the register window must fit in the address space, and a `key` is a name of QEMU's `QKeyCode` other than `unmapped` (as `up` or `ret`)",
                path.display()
            ));
        }
        if config
            .virtio_gpu
            .iter()
            .any(|gpu| gpu.base_addr.checked_add(VIRTIO_MMIO_WINDOW).is_none())
        {
            return Err(format!(
                "invalid `[[virtio_gpu]]` in `{}`: the register window must fit in the address space",
                path.display()
            ));
        }
        if let Some(flash) = config.pflash_cfi01.iter().find(|flash| {
            flash.base_addr.checked_add(flash.size).is_none()
                || !flash.sector_size.is_power_of_two()
                || !flash.size.is_multiple_of(flash.sector_size)
                || !flash.base_addr.is_multiple_of(flash.sector_size)
                || !matches!(flash.device_width, 1 | 2 | 4)
                || !config.kalloc.iter().any(|kalloc| {
                    kalloc.base_addr as u64 == flash.base_addr && kalloc.size as u64 == flash.size
                })
        }) {
            return Err(format!(
                "invalid `[[pflash_cfi01]]` at {:#x} in `{}`: the window must fit in the address space, `sector_size` must be a power of two that divides `base_addr` and `size`, `device_width` must be 1, 2 or 4, and a `[[kalloc]]` region with the same `base_addr` and `size` must hold the array",
                flash.base_addr,
                path.display()
            ));
        }
        let pci_slots: Vec<u8> = config
            .virtio_rng_pci
            .iter()
            .map(|rng| rng.slot)
            .chain(config.virtio_blk_pci.iter().map(|blk| blk.slot))
            .chain(config.virtio_console_pci.iter().map(|console| console.slot))
            .chain(config.virtio_net_pci.iter().map(|net| net.slot))
            .chain(config.virtio_keyboard_pci.iter().map(|keyboard| keyboard.slot))
            .collect();
        let mut distinct = pci_slots.clone();
        distinct.sort_unstable();
        distinct.dedup();
        if config.pci.is_none() && !pci_slots.is_empty()
            || pci_slots.iter().any(|slot| !(1..32).contains(slot))
            || distinct.len() != pci_slots.len()
            || config.virtio_rng_pci.iter().any(|rng| !(1..=MAX_VECTORS).contains(&rng.vectors))
            || config.virtio_blk_pci.iter().any(|blk| !(1..=MAX_VECTORS).contains(&blk.vectors))
            || config.virtio_console_pci.iter().any(|console| !(1..=MAX_VECTORS).contains(&console.vectors))
            || config.virtio_net_pci.iter().any(|net| !(1..=MAX_VECTORS).contains(&net.vectors))
            || config
                .virtio_keyboard_pci
                .iter()
                .any(|keyboard| !(1..=MAX_VECTORS).contains(&keyboard.vectors))
            || config.virtio_blk_pci.iter().any(|blk| {
                blk.capacity_sectors.checked_mul(512).is_none_or(|size| size > config.total_mem_size)
            })
        {
            return Err(format!(
                "invalid PCI devices in `{}`: they need `[pci]`, each in its own `slot` from 1 to 31, 1 to {MAX_VECTORS} `vectors`, and a disk no larger than RAM",
                path.display()
            ));
        }
        if let Some(pci) = &config.pci
            && (!config.page_table
                || !(1..=PCI_MAX_BUSES).contains(&pci.buses)
                || !pci.ecam_base.is_multiple_of(pci.ecam_size().next_power_of_two())
                || pci.ecam_base < config.total_mem_size
                || pci.ecam_base.checked_add(pci.ecam_size()).is_none()
                || pci.mem32_base < config.total_mem_size
                || pci.mem64_base < config.total_mem_size
                || !pci.mem32_base.is_multiple_of(PCI_MEM32_PER_DEVICE)
                || !pci.mem64_base.is_multiple_of(PCI_MEM64_PER_DEVICE)
                || pci_devices(&config) as u64 * PCI_MEM32_PER_DEVICE > u64::MAX - pci.mem32_base
                || pci_devices(&config) as u64 * PCI_MEM64_PER_DEVICE > u64::MAX - pci.mem64_base)
        {
            return Err(format!(
                "invalid `[pci]` in `{}`: it needs `page_table = true`, 1 to {PCI_MAX_BUSES} `buses`, `ecam_base` aligned to the window of the buses (1 MiB each, rounded up to a power of two), `mem32_base` to {PCI_MEM32_PER_DEVICE:#x} and `mem64_base` to {PCI_MEM64_PER_DEVICE:#x}, and every address outside RAM and below the end of the address space",
                path.display()
            ));
        }
        // The device bus (`bus.rs`) sends an access to the one device whose
        // window it overlaps.
        let mut windows: Vec<(u64, u64, &str)> = Vec::new();
        if let Some(blk) = &config.virtio_blk {
            windows.push((blk.mmio_base, VIRTIO_MMIO_WINDOW, "[virtio_blk]"));
        }
        for uart in config.uart16550.iter().filter(|uart| uart.port_base.is_none()) {
            windows.push((uart.base_addr, 8 << uart.reg_shift, "[[uart16550]]"));
        }
        if let Some(clint) = &config.clint {
            windows.push((clint.base_addr, CLINT_WINDOW, "[clint]"));
        }
        if let Some(plic) = &config.plic {
            windows.push((plic.base_addr, PLIC_WINDOW, "[plic]"));
        }
        if let Some(ioapic) = &config.ioapic {
            windows.push((ioapic.base_addr, IOAPIC_WINDOW, "[ioapic]"));
        }
        if let Some(lapic) = &config.lapic {
            windows.push((lapic.base_addr, LAPIC_WINDOW, "[lapic]"));
        }
        if let Some(hpet) = &config.hpet {
            windows.push((hpet.base_addr, HPET_WINDOW, "[hpet]"));
        }
        for transport in &config.virtio_mmio_empty {
            windows.push((transport.base_addr, VIRTIO_MMIO_EMPTY_WINDOW, "[[virtio_mmio_empty]]"));
        }
        for rng in &config.virtio_rng {
            windows.push((rng.base_addr, VIRTIO_MMIO_WINDOW, "[[virtio_rng]]"));
        }
        for console in &config.virtio_console {
            windows.push((console.base_addr, VIRTIO_MMIO_WINDOW, "[[virtio_console]]"));
        }
        for net in &config.virtio_net {
            windows.push((net.base_addr, VIRTIO_MMIO_WINDOW, "[[virtio_net]]"));
        }
        for gpu in &config.virtio_gpu {
            windows.push((gpu.base_addr, VIRTIO_MMIO_WINDOW, "[[virtio_gpu]]"));
        }
        for keyboard in &config.virtio_keyboard {
            windows.push((keyboard.base_addr, VIRTIO_MMIO_WINDOW, "[[virtio_keyboard]]"));
        }
        for flash in &config.pflash_cfi01 {
            windows.push((flash.base_addr, flash.size, "[[pflash_cfi01]]"));
        }
        if let Some(pci) = &config.pci {
            windows.push((pci.ecam_base, pci.ecam_size(), "[pci]"));
            // The BARs the machine assigns to the devices.
            let n = pci_devices(&config) as u64;
            windows.push((pci.mem32_base, n * PCI_MEM32_PER_DEVICE, "[pci] mem32_base"));
            windows.push((pci.mem64_base, n * PCI_MEM64_PER_DEVICE, "[pci] mem64_base"));
        }
        windows.sort_unstable();
        if let Some(pair) = windows.windows(2).find(|pair| pair[0].0 + pair[0].1 > pair[1].0) {
            return Err(format!(
                "invalid devices in `{}`: the register windows of `{}` at {:#x} and `{}` at {:#x} overlap",
                path.display(),
                pair[0].2,
                pair[0].0,
                pair[1].2,
                pair[1].0
            ));
        }
        if !config.memory_map.is_empty() {
            let page = page_size() as u64;
            let mut sorted = config.memory_map.clone();
            sorted.sort_by_key(|e| (e.base, e.len));
            let mut prev_end = 0u64;
            for entry in &sorted {
                if entry.len == 0
                    || !entry.base.is_multiple_of(page)
                    || !entry.len.is_multiple_of(page)
                {
                    return Err(format!(
                        "invalid `[[memory_map]]` in `{}`: base ({:#x}) and len ({:#x}) must be non-zero multiples of {page:#x}",
                        path.display(),
                        entry.base,
                        entry.len
                    ));
                }
                let Some(end) = entry.base.checked_add(entry.len) else {
                    return Err(format!(
                        "invalid `[[memory_map]]` in `{}`: entry at {:#x} overflows",
                        path.display(),
                        entry.base
                    ));
                };
                if end > config.total_mem_size {
                    return Err(format!(
                        "invalid `[[memory_map]]` in `{}`: entry [{:#x}, {:#x}) exceeds `total_mem_size` ({:#x})",
                        path.display(),
                        entry.base,
                        end,
                        config.total_mem_size
                    ));
                }
                if entry.base < prev_end {
                    return Err(format!(
                        "invalid `[[memory_map]]` in `{}`: overlapping entries at {:#x}",
                        path.display(),
                        entry.base
                    ));
                }
                prev_end = end;
            }
            let kernel_end =
                PhysConfig::kernel_code_size_for(config.cpu_local_size() as usize) as u64;
            let mut covered = 0u64;
            for entry in &sorted {
                if entry.kind != MemoryMapKind::Usable {
                    continue;
                }
                if entry.base <= covered && entry.base + entry.len > covered {
                    covered = entry.base + entry.len;
                }
            }
            if covered < kernel_end {
                return Err(format!(
                    "invalid `[[memory_map]]` in `{}`: usable RAM must cover the kernel image [0x0, {kernel_end:#x})",
                    path.display()
                ));
            }
        }
        for pool in &config.pool {
            if config.page_table
                || pool.size == 0
                || pool
                    .base_addr
                    .checked_add(pool.size)
                    .is_none_or(|end| end as u64 > config.total_mem_size)
            {
                return Err(format!(
                    "invalid `[[pool]]` `{}` in `{}`: a pool needs `page_table = false` and a non-empty range inside `total_mem_size`",
                    pool.name,
                    path.display()
                ));
            }
        }
        Ok(config)
    }

    pub fn memory_map(&self) -> &[MemoryMapEntry] {
        &self.memory_map
    }

    pub fn total_mem_size(&self) -> u64 {
        self.total_mem_size
    }

    pub fn stack_mem_size(&self) -> u64 {
        self.stack_mem_size
    }

    pub fn cpu_local_size(&self) -> u64 {
        self.cpu_local_size.unwrap_or_else(config_cpu_local_size)
    }

    pub fn cpu_local_size_explicit(&self) -> bool {
        self.cpu_local_size.is_some()
    }

    pub fn page_table_enabled(&self) -> bool {
        self.page_table
    }

    pub fn kernel_code_in_linear_map(&self) -> bool {
        self.kernel_code_in_linear_map
    }

    pub fn symbol_addr(&self, symbol: &str) -> Option<u64> {
        self.layout.get(symbol).copied()
    }

    pub fn layout_symbols(&self) -> impl Iterator<Item = (&str, u64)> {
        self.layout.iter().map(|(name, addr)| (name.as_str(), *addr))
    }

    pub fn link_sections(&self) -> &[LinkSectionToml] {
        &self.link_section
    }

    pub fn get_kalloc(&self, base_addr: usize) -> Option<&KAlloc> {
        self.kalloc.iter().find(|kalloc| kalloc.base_addr == base_addr)
    }

    /// The `[[pool]]` that contains `addr`, if any.
    pub fn pool_containing(&self, addr: usize) -> Option<&PoolToml> {
        self.pool.iter().find(|pool| addr.wrapping_sub(pool.base_addr) < pool.size)
    }

    /// The `[[kalloc]]` regions.
    pub fn kallocs(&self) -> &[KAlloc] {
        &self.kalloc
    }

    /// The `[[kalloc]]` region that contains `addr`, if any.
    pub fn kalloc_containing(&self, addr: usize) -> Option<&KAlloc> {
        self.kalloc.iter().find(|kalloc| addr.wrapping_sub(kalloc.base_addr) < kalloc.size)
    }

    pub fn prefers_user_implementation(&self, symbol_name: &str) -> bool {
        self.user_preferred_symbol.get(symbol_name).copied().unwrap_or(false)
    }

    pub fn irq(&self) -> &IrqConfigToml {
        &self.irq
    }

    pub fn smp(&self) -> &SmpConfigToml {
        &self.smp
    }

    pub fn virtio_blk(&self) -> Option<&VirtioBlkConfigToml> {
        self.virtio_blk.as_ref()
    }

    pub fn uart16550(&self) -> &[Uart16550ConfigToml] {
        &self.uart16550
    }

    pub fn clint(&self) -> Option<&ClintConfigToml> {
        self.clint.as_ref()
    }

    pub fn plic(&self) -> Option<&PlicConfigToml> {
        self.plic.as_ref()
    }

    pub fn ioapic(&self) -> Option<&IoApicConfigToml> {
        self.ioapic.as_ref()
    }

    pub fn lapic(&self) -> Option<&LapicConfigToml> {
        self.lapic.as_ref()
    }

    pub fn hpet(&self) -> Option<&HpetConfigToml> {
        self.hpet.as_ref()
    }

    pub fn i8042(&self) -> Option<&I8042ConfigToml> {
        self.i8042.as_ref()
    }

    pub fn pit(&self) -> Option<&PitConfigToml> {
        self.pit.as_ref()
    }

    pub fn rtc(&self) -> Option<&RtcConfigToml> {
        self.rtc.as_ref()
    }

    pub fn isa_debug_exit(&self) -> Option<&IsaDebugExitConfigToml> {
        self.isa_debug_exit.as_ref()
    }

    pub fn cpuid(&self) -> &CpuidConfigToml {
        &self.cpuid
    }

    pub fn acpi(&self) -> Option<&AcpiConfigToml> {
        self.acpi.as_ref()
    }

    pub fn initrd(&self) -> Option<&InitrdToml> {
        self.initrd.as_ref()
    }

    pub fn cmdline(&self) -> Option<&str> {
        self.cmdline.as_deref()
    }

    pub fn user(&self) -> Option<&UserToml> {
        self.user.as_ref()
    }

    pub fn cpu_regs(&self) -> &[CpuRegToml] {
        &self.cpu_reg
    }

    pub fn tlb_enabled(&self) -> bool {
        self.tlb.is_some()
    }

    pub fn virtio_mmio_empty(&self) -> &[VirtioMmioEmptyConfigToml] {
        &self.virtio_mmio_empty
    }

    pub fn virtio_rng(&self) -> &[VirtioRngConfigToml] {
        &self.virtio_rng
    }

    pub fn virtio_console(&self) -> &[VirtioConsoleConfigToml] {
        &self.virtio_console
    }

    pub fn virtio_net(&self) -> &[VirtioNetConfigToml] {
        &self.virtio_net
    }

    pub fn virtio_gpu(&self) -> &[VirtioGpuConfigToml] {
        &self.virtio_gpu
    }

    pub fn virtio_keyboard(&self) -> &[VirtioKeyboardConfigToml] {
        &self.virtio_keyboard
    }

    pub fn pci(&self) -> Option<&PciConfigToml> {
        self.pci.as_ref()
    }

    pub fn virtio_rng_pci(&self) -> &[VirtioRngPciConfigToml] {
        &self.virtio_rng_pci
    }

    pub fn virtio_blk_pci(&self) -> &[VirtioBlkPciConfigToml] {
        &self.virtio_blk_pci
    }

    pub fn virtio_console_pci(&self) -> &[VirtioConsolePciConfigToml] {
        &self.virtio_console_pci
    }

    pub fn virtio_net_pci(&self) -> &[VirtioNetPciConfigToml] {
        &self.virtio_net_pci
    }

    pub fn virtio_keyboard_pci(&self) -> &[VirtioKeyboardPciConfigToml] {
        &self.virtio_keyboard_pci
    }

    pub fn pflash_cfi01(&self) -> &[PflashCfi01ConfigToml] {
        &self.pflash_cfi01
    }
}

/// Enable page table by default.
/// FIXME: default to false if asterinas migrates to toml config.
fn config_page_table() -> bool {
    true
}

pub fn config_stack_mem_size() -> u64 {
    0x4000 // 16 KB
}

pub const fn config_cpu_local_size() -> u64 {
    0x1_0000 // 64 KB
}

/// A link section laid out as one array: `start` names its first element and
/// `end` the address just past its last one.
#[derive(Clone, Debug, Deserialize)]
pub struct LinkSectionToml {
    pub name: String,
    pub start: String,
    pub end: String,
}

/// Memory that an allocator of the kernel manages, at physical addresses
/// `base_addr..base_addr + size`.
#[derive(Clone, Debug, Deserialize)]
pub struct PoolToml {
    pub name: String,
    pub base_addr: usize,
    pub size: usize,
}

#[derive(Clone, Debug, Deserialize)]
pub struct KAlloc {
    pub name: String,
    pub base_addr: usize,
    pub size: usize,
    pub align: usize,
    /// A file whose bytes the region holds when the machine starts, as when a
    /// loader has put an image there before reset (QEMU's `-device loader`).
    /// A relative path is taken from the directory of the configuration file.
    /// The rest of the region reads as zero.
    #[serde(default)]
    pub file: Option<String>,
    /// The contents of `file`, read when the configuration is loaded.
    #[serde(skip)]
    pub contents: Vec<u8>,
}

/// `[user] program`: a file of steps, but not with inline steps too.
#[test]
fn user_program() {
    let dir = std::env::temp_dir().join(format!("kmiri-user-program-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("p.toml"), "[[step]]\nnr = 60\nargs = [\"0\"]\n").unwrap();
    let config = |text: &str| {
        let path = dir.join("kmiri.toml");
        fs::write(&path, format!("total_mem_size = 0x1000000\n{text}")).unwrap();
        KMiriConfigToml::new(&path)
    };
    let programs = config("[user]\nprogram = \"p.toml\"\n").unwrap().user.unwrap().programs;
    assert_eq!((programs.len(), programs[0].step.len(), programs[0].step[0].nr), (1, 1, Some(60)));
    // Several programs, and a program that forks.
    fs::write(
        dir.join("f.toml"),
        "[[step]]\nnr = 57\nchild = \"worker\"\n[[child]]\nname = \"worker\"\n[[child.step]]\nnr = 60\n",
    )
    .unwrap();
    let programs =
        config("[user]\nprogram = [\"p.toml\", \"f.toml\"]\n").unwrap().user.unwrap().programs;
    assert_eq!((programs.len(), programs[1].child_list("worker")), (2, Some(1)));
    assert_eq!(programs[1].steps(1)[0].nr, Some(60));
    let programs = config("[user]\nprogram = [\"p.toml\", { file = \"f.toml\", entry = 0x8000 }]\n")
        .unwrap()
        .user
        .unwrap()
        .programs;
    assert_eq!((programs[0].entry, programs[1].entry), (None, Some(0x8000)));
    let twice = config(
        "[user]\nprogram = [{ file = \"p.toml\", entry = 1 }, { file = \"f.toml\", entry = 1 }]\n",
    )
    .unwrap_err();
    assert!(twice.contains("two programs have the entry 0x1"), "{twice}");
    let inline = config("[[user.step]]\nnr = 57\nchild = \"w\"\n[[user.child]]\nname = \"w\"\n")
        .unwrap()
        .user
        .unwrap()
        .programs;
    assert_eq!((inline.len(), inline[0].child.len()), (1, 1));
    let unknown = config("[[user.step]]\nnr = 57\nchild = \"w\"\n").unwrap_err();
    assert!(unknown.contains("no `[[child]]` table is called `w`"), "{unknown}");
    let both = config("[user]\nprogram = \"p.toml\"\n[[user.step]]\nnr = 60\n").unwrap_err();
    assert!(both.contains("both a `program` and `[[user.step]]`s"), "{both}");
    let missing = config("[user]\nprogram = \"q.toml\"\n").unwrap_err();
    assert!(missing.contains("failed to read the user program"), "{missing}");
    // Steps that go elsewhere.
    let branches = config(
        "[[user.step]]\nnr = 39\nexpect = \"1\"\nelse = \"end\"\n[[user.step]]\nnr = 60\nlabel = \"end\"\n",
    )
    .unwrap()
    .user
    .unwrap()
    .programs;
    assert_eq!(branches[0].label(0, "end"), Some(1));
    let nowhere = config("[[user.step]]\nnr = 39\nexpect = \"1\"\nelse = \"x\"\n").unwrap_err();
    assert!(nowhere.contains("no step of the list has the label `x`"), "{nowhere}");
    let unchecked = config("[[user.step]]\nnr = 39\nelse = \"x\"\nlabel = \"x\"\n").unwrap_err();
    assert!(unchecked.contains("`else` belongs to a step that checks something"), "{unchecked}");
    let twice =
        config("[[user.step]]\nnr = 39\nlabel = \"x\"\n[[user.step]]\nnr = 60\nlabel = \"x\"\n")
            .unwrap_err();
    assert!(twice.contains("two steps of the list have the label `x`"), "{twice}");
    // Signal handlers.
    let handlers = config(
        "[[user.step]]\nnr = 60\n[[user.child]]\nname = \"w\"\n[[user.handler]]\nname = \"h\"\n[[user.handler.step]]\nnr = 15\n",
    )
    .unwrap()
    .user
    .unwrap()
    .programs;
    let p = &handlers[0];
    assert_eq!(
        (p.lists(), p.handler_list(0), p.list_name(2), p.steps(2)[0].nr),
        (3, 2, "h", Some(15))
    );
    let same = config(
        "[[user.child]]\nname = \"a\"\n[[user.handler]]\nname = \"a\"\n[[user.step]]\nnr = 60\n",
    )
    .unwrap_err();
    assert!(same.contains("two `[[child]]` or `[[handler]]` tables are called `a`"), "{same}");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn layout() {
    let config: KMiriConfigToml = basic_toml::from_str(
        "
[layout]
_stext   = 0x80000000
_etext   = 0x8001b600
_sflash  = 0x80000000
_eflash  = 0x80200000
_sapps   = 0x80100000
_eapps   = 0x80200000
_ssram   = 0x80200000
_esram   = 0x80400000
_sappmem = 0x8021b680
_eappmem = 0x80400000
",
    )
    .unwrap();
    assert_eq!(config.layout["_stext"], 0x80000000);
    assert_eq!(config.layout["_sapps"], 0x80100000);
    assert_eq!(config.layout["_eappmem"], 0x80400000);
}

#[test]
fn irq_defaults_and_values() {
    let config: KMiriConfigToml = basic_toml::from_str("total_mem_size = 0x8000000\n").unwrap();
    assert!(!config.irq().enabled());

    let config: KMiriConfigToml = basic_toml::from_str(
        r#"
total_mem_size = 0x8000000

[irq]
enabled = true
tick_interval_basic_blocks = 8
inject_at_basic_blocks = [12, 20]
random_injection_rate = 0.25
random_seed = 7
trace = true
"#,
    )
    .unwrap();
    assert!(config.irq().enabled());
    assert_eq!(config.irq().tick_interval_basic_blocks(), 8);
    assert_eq!(config.irq().inject_at_basic_blocks(), [12, 20]);
    assert_eq!(config.irq().random_injection_rate(), 0.25);
    assert_eq!(config.irq().random_seed(), 7);
    assert!(config.irq().trace());
}

/// The number of PCI devices the config has.
fn pci_devices(config: &KMiriConfigToml) -> usize {
    config.virtio_rng_pci.len()
        + config.virtio_blk_pci.len()
        + config.virtio_console_pci.len()
        + config.virtio_net_pci.len()
        + config.virtio_keyboard_pci.len()
}
