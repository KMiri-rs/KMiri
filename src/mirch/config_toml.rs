use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::Path;

use object::Object;
use serde::Deserialize;

use super::clock::ClockConfigToml;
use super::config::{PhysConfig, page_size};
use super::cpuid::CpuidConfigToml;
use super::irq::IrqSource;
use super::virtio_blk::VirtioBlkConfigToml;
use super::virtio_console::{VIRTIO_CONSOLE_MAX_INPUT, VirtioConsoleConfigToml};
use super::virtio_gpu::VirtioGpuConfigToml;
use super::virtio_input::{VirtioKeyboardConfigToml, key_code};
use super::virtio_mmio::VIRTIO_MMIO_WINDOW;
use super::virtio_mmio_empty::VirtioMmioEmptyConfigToml;
use super::virtio_net::{VirtioNetConfigToml, parse_mac};
use super::virtio_rng::VirtioRngConfigToml;
use crate::snapshot::SnapshotToml;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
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
    /// Private interpreter stack of each Rust user flow, not a mapped user stack.
    #[serde(default)]
    pub(crate) user_stack_size: Option<u64>,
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
    /// The machine's virtual time (`clock.rs`).
    #[serde(default)]
    clock: ClockConfigToml,
    /// Interrupts that the machine raises or holds back on purpose (`irq.rs`,
    /// `irq_points.rs`).
    #[serde(default)]
    irq: IrqConfigToml,
    /// Configuration for the simulated CPUs.
    #[serde(default)]
    smp: SmpConfigToml,
    /// What the CPUID of the x86 CPUs reports (`cpuid.rs`).
    #[serde(default)]
    cpuid: CpuidConfigToml,
    /// A TLB for every CPU (`tlb.rs`).
    #[serde(default)]
    tlb: Option<super::TlbConfigToml>,
    /// Whether the accesses of the devices to memory go through address
    /// translation, an IOMMU (`dma.rs`).
    #[serde(default)]
    dma_translation: bool,
    /// Virtio block devices on the MMIO transport (`virtio_blk.rs`).
    #[serde(default)]
    virtio_blk: Vec<VirtioBlkConfigToml>,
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
    /// Optional firmware memory map entries (`[[memory_map]]`).
    /// Ranges omitted below `total_mem_size` are non-RAM holes.
    /// When omitted, KMiri uses a default map with a firmware hole and a reserved
    /// region above the kernel image when `total_mem_size` is large enough.
    #[serde(default)]
    memory_map: Vec<MemoryMapEntry>,
    /// An initial RAM disk, as a boot loader hands it to the kernel
    /// (`boot_info.rs`).
    #[serde(default)]
    initrd: Option<InitrdToml>,
    /// The kernel command line, as a boot loader hands it to the kernel
    /// (QEMU's `-append`; `boot_info.rs`).
    #[serde(default)]
    cmdline: Option<String>,
    /// The user program, as a script of system calls
    /// (`shims/kmiri_user.rs`).
    #[serde(default)]
    user: Option<UserToml>,
    /// Runs that share their beginning (`snapshot.rs`).
    #[serde(default)]
    snapshot: Option<SnapshotToml>,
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
    /// Independently linked native images, selected by GNU build ID.
    #[serde(default)]
    pub binary: Vec<UserBinaryToml>,
    /// The programs, read when the configuration is loaded.
    #[serde(skip)]
    pub programs: Vec<UserProgramToml>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserBinaryToml {
    pub name: String,
    pub build_id: String,
    pub rlib_crate: String,
    #[serde(default)]
    pub rlib_deps: Vec<String>,
    pub elf_path: String,
    #[serde(skip)]
    pub(crate) elf: std::sync::Arc<[u8]>,
}

fn load_user_binaries(path: &Path, binaries: &mut [UserBinaryToml]) -> Result<(), String> {
    let mut ids = HashSet::new();
    let mut names = HashSet::new();
    let mut crates = HashSet::new();
    for binary in binaries {
        let file = path.parent().unwrap_or(Path::new(".")).join(&binary.elf_path);
        binary.elf = fs::read(&file)
            .map_err(|e| format!("cannot read user ELF {}: {e}", file.display()))?
            .into();
        let elf = object::read::elf::ElfFile64::<object::LittleEndian>::parse(&*binary.elf)
            .map_err(|e| format!("invalid ELF {}: {e}", file.display()))?;
        let id = elf.build_id().map_err(|e| e.to_string())?
            .filter(|id| !id.is_empty()).ok_or("missing ELF build ID")?;
        binary.build_id.make_ascii_lowercase();
        if binary.build_id != id.iter().map(|b| format!("{b:02x}")).collect::<String>() {
            return Err(format!("ELF build ID mismatch for {}", binary.name));
        }
        if binary.name.is_empty() || binary.rlib_crate.is_empty()
            || !ids.insert(&binary.build_id) || !names.insert(&binary.name)
            || !crates.insert(&binary.rlib_crate)
        {
            return Err(format!("invalid or duplicate [[user.binary]]: {}", binary.name));
        }
        let mut deps = HashSet::new();
        for dep in &binary.rlib_deps {
            if dep.is_empty() || dep == &binary.rlib_crate || !deps.insert(dep) {
                return Err(format!(
                    "invalid or duplicate rlib_deps entry `{dep}` for {}",
                    binary.name
                ));
            }
        }
    }
    Ok(())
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
    /// The kind in the memory map of the boot information (`boot_info.rs`).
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
    /// Make the timer expire at the point. Only for `"timer"`.
    #[default]
    Raise,
    /// Hold back the interrupts of the source that the machine raises until
    /// the point is reached, then deliver them there; after `max_hold_steps`
    /// steps of holding, deliver them anyway.
    Hold,
}

/// One program point at which an interrupt is delivered: before statement
/// `statement` (the terminator if it equals the statement count) of basic
/// block `block` of a function whose name contains `function` (with `exact`:
/// whose name is `function`), the
/// `occurrence`-th time a CPU reaches that point with interrupts enabled and
/// able to take the interrupt (`irq_points.rs`), and only while a function whose name contains
/// `within`, if given, is on the stack. Each entry counts the reaches of its
/// point by itself; when two entries at one point are due at the same reach,
/// the first in the config is delivered there and the other at the next reach
/// that counts. Or, with `user = true` in place of `function` and the rest of
/// the point, in user mode: the `occurrence`-th time the kernel returns there.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IrqInjectToml {
    /// The interrupt: `"timer"` (the default), `"ipi"` or the number of a
    /// device's line, the last two only to hold back.
    #[serde(default = "default_source")]
    pub source: IrqSource,
    #[serde(default)]
    pub user: bool,
    /// Empty with `user`.
    #[serde(default)]
    pub function: String,
    /// The function's name is `function`, rather than containing it. The
    /// closures of a function have names that start with its name
    /// (`f::{closure#0}`); this tells the function from them.
    #[serde(default)]
    pub exact: bool,
    #[serde(default)]
    pub within: Option<String>,
    /// `None` with `user` only.
    #[serde(default)]
    pub block: Option<u32>,
    #[serde(default)]
    pub statement: usize,
    #[serde(default = "default_occurrence")]
    pub occurrence: u64,
    #[serde(default)]
    pub mode: IrqInjectMode,
    #[serde(default = "default_max_hold_steps")]
    pub max_hold_steps: u64,
}

fn default_source() -> IrqSource {
    IrqSource::Timer
}

fn default_occurrence() -> u64 {
    1
}

fn default_max_hold_steps() -> u64 {
    1_000_000
}

/// Configuration for deterministic and randomized interrupt injection.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct IrqConfigToml {
    /// What the three injection counters below count. Each gives the CPU a
    /// timer interrupt: its timer expires early, with time moving on to its
    /// deadline, if it is on (`MiriMachine::expire_timer`).
    unit: IrqUnit,
    tick_interval_basic_blocks: u64,
    inject_at_basic_blocks: Vec<u64>,
    random_injection_rate: f64,
    random_seed: u64,
    /// Interrupts delivered at program points.
    inject: Vec<IrqInjectToml>,
    /// Print every program point reached in a function whose name contains
    /// one of these strings, once per point and interrupt state, for choosing
    /// `[[irq.inject]]` points.
    list_points: Vec<String>,
    trace: bool,
}

impl IrqConfigToml {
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

    pub fn inject(&self) -> &[IrqInjectToml] {
        &self.inject
    }

    /// Adds the entries of a branch (`snapshot.rs`).
    pub fn add_injects(&mut self, injects: &[IrqInjectToml]) {
        self.inject.extend_from_slice(injects);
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
            for blk in &mut config.virtio_blk {
                super::virtio_blk::load_disk_image(dir, &blk.file, &mut blk.capacity_sectors, &mut blk.image)
                    .map_err(|err| invalid("[[virtio_blk]]", err))?;
            }
        }
        if let Some(user) = &mut config.user {
            let inline = UserProgramToml {
                step: std::mem::take(&mut user.step),
                child: std::mem::take(&mut user.child),
                handler: std::mem::take(&mut user.handler),
                entry: None,
            };
            if !user.binary.is_empty() {
                if user.program.is_some() || !inline.step.is_empty() || !inline.child.is_empty()
                    || !inline.handler.is_empty()
                {
                    return Err("cannot mix [[user.binary]] with user scripts".into());
                }
                load_user_binaries(path, &mut user.binary)?;
            } else if let Some(program) = &user.program {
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
        if let Some(snapshot) = &mut config.snapshot {
            snapshot
                .check(&config.irq.inject, config.smp.num_cpus, rate > 0.0)
                .map_err(|err| format!("invalid `[snapshot]` in `{}`: {err}", path.display()))?;
            if config.virtio_gpu.iter().any(|gpu| gpu.screendump.is_some()) {
                return Err(format!(
                    "invalid `[snapshot]` in `{}`: the branches would write one `screendump` file of `[[virtio_gpu]]`",
                    path.display()
                ));
            }
            if let Some(dir) = &mut snapshot.dir {
                // The interpreter runs in another directory than the compiler.
                *dir = std::path::absolute(path.parent().unwrap_or(Path::new("")).join(&*dir))
                    .map_err(|err| format!("the `dir` of `[snapshot]`: {err}"))?;
            }
        }
        // Those of the branches of a `[snapshot]` as well.
        let injects: Vec<&IrqInjectToml> = config
            .irq
            .inject
            .iter()
            .chain(config.snapshot.iter().flat_map(|snapshot| snapshot.injects()))
            .collect();
        for (i, inject) in injects.iter().enumerate() {
            let entry = match i.checked_sub(config.irq.inject.len()) {
                None => format!("`[[irq.inject]]` #{i}"),
                Some(i) => format!("`[[snapshot.branch.inject]]` #{i}"),
            };
            if inject.user
                && (!inject.function.is_empty()
                    || inject.exact
                    || inject.block.is_some()
                    || inject.statement != 0)
                || !inject.user && inject.block.is_none()
            {
                return Err(format!(
                    "invalid {entry} in `{}`: the place is either `function` with `block`, or `user = true`",
                    path.display()
                ));
            }
            if !inject.user && inject.function.is_empty()
                || inject.within.as_ref().is_some_and(|w| w.is_empty())
                || inject.occurrence == 0
            {
                return Err(format!(
                    "invalid {entry} in `{}`: `function` and `within` must not be empty, and `occurrence` counts from 1",
                    path.display()
                ));
            }
        }
        let refused = injects
            .iter()
            .filter(|inject| inject.mode == IrqInjectMode::Raise)
            .find_map(|inject| match inject.source {
                IrqSource::Timer => None,
                IrqSource::Ipi => Some("an inter-processor interrupt that no CPU sent cannot arrive, so `source = \"ipi\"` needs `mode = \"hold\"`".to_string()),
                IrqSource::Line(line) => Some(format!(
                    "an interrupt that no device raised cannot arrive, so `source = {line}` needs `mode = \"hold\"`, which delays the one that the device raises"
                )),
            });
        if let Some(why) = refused {
            return Err(format!("invalid `[irq]` in `{}`: {why}", path.display()));
        }
        if config.clock.nanos_per_basic_block() == 0 {
            return Err(format!(
                "invalid `[clock].nanos_per_basic_block` in `{}`: expected at least 1",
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
        if config.user_stack_size.is_some_and(|size| {
            size == 0 || size > config.total_mem_size || !size.is_multiple_of(page_size() as u64)
        }) {
            return Err(format!("invalid user_stack_size in {}: expected whole pages within memory", path.display()));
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
        if config.virtio_blk.iter().any(|blk| {
            blk.capacity_sectors.checked_mul(512).is_none_or(|size| size > config.total_mem_size)
        }) {
            return Err(format!(
                "invalid `[[virtio_blk]]` in `{}`: the disk must be no larger than RAM",
                path.display()
            ));
        }
        if config.virtio_console.iter().any(|console| {
            console.input.iter().map(|input| input.bytes.len()).sum::<usize>()
                > VIRTIO_CONSOLE_MAX_INPUT
        }) {
            return Err(format!(
                "invalid `[[virtio_console]]` in `{}`: the `bytes` of the input are at most {VIRTIO_CONSOLE_MAX_INPUT} in all",
                path.display()
            ));
        }
        if config.virtio_net.iter().any(|net| parse_mac(&net.mac).is_none()) {
            return Err(format!(
                "invalid `[[virtio_net]]` in `{}`: `mac` is six bytes as `52:54:00:12:34:56`",
                path.display()
            ));
        }
        if config
            .virtio_keyboard
            .iter()
            .flat_map(|keyboard| &keyboard.input)
            .any(|input| key_code(&input.key).is_none())
        {
            return Err(format!(
                "invalid `[[virtio_keyboard]]` in `{}`: a `key` is a name of QEMU's `QKeyCode` other than `unmapped` (as `up` or `ret`)",
                path.display()
            ));
        }
        // The device bus (`bus.rs`) sends an access to the one device whose
        // window it overlaps, and a line (`irq.rs`) has one device.
        let mut devices = config.devices();
        devices.sort_unstable();
        for (n, &(base, irq, name)) in devices.iter().enumerate() {
            let invalid = |what: String| {
                Err(format!("invalid `[[{name}]]` at {base:#x} in `{}`: {what}", path.display()))
            };
            if (config.page_table && base < config.total_mem_size)
                || !base.is_multiple_of(VIRTIO_MMIO_WINDOW)
                || base.checked_add(VIRTIO_MMIO_WINDOW).is_none()
            {
                return invalid(format!(
                    "`base_addr` must be outside RAM and aligned to {VIRTIO_MMIO_WINDOW:#x}"
                ));
            }
            for &(other_base, other_irq, other) in &devices[..n] {
                if other_base == base {
                    return invalid(format!("a `[[{other}]]` has the same registers"));
                }
                if other_irq == irq {
                    return invalid(format!(
                        "the `[[{other}]]` at {other_base:#x} is on the same interrupt line, {irq}"
                    ));
                }
            }
        }
        for inject in &injects {
            if let IrqSource::Line(line) = inject.source
                && !devices.iter().any(|&(_, irq, _)| irq == line)
            {
                return Err(format!(
                    "invalid `[irq]` in `{}`: no device is on interrupt line {line}",
                    path.display()
                ));
            }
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

    pub fn clock(&self) -> &ClockConfigToml {
        &self.clock
    }

    /// The devices, each with the address of its registers, its interrupt line
    /// and the name of its section.
    fn devices(&self) -> Vec<(u64, u32, &'static str)> {
        let blk = self.virtio_blk.iter().map(|d| (d.base_addr, d.irq, "virtio_blk"));
        let rng = self.virtio_rng.iter().map(|d| (d.base_addr, d.irq, "virtio_rng"));
        let console = self.virtio_console.iter().map(|d| (d.base_addr, d.irq, "virtio_console"));
        let net = self.virtio_net.iter().map(|d| (d.base_addr, d.irq, "virtio_net"));
        let gpu = self.virtio_gpu.iter().map(|d| (d.base_addr, d.irq, "virtio_gpu"));
        let keyboard = self.virtio_keyboard.iter().map(|d| (d.base_addr, d.irq, "virtio_keyboard"));
        let empty = self.virtio_mmio_empty.iter().map(|d| (d.base_addr, d.irq, "virtio_mmio_empty"));
        blk.chain(rng).chain(console).chain(net).chain(gpu).chain(keyboard).chain(empty).collect()
    }

    pub fn dma_translation(&self) -> bool {
        self.dma_translation
    }

    pub fn virtio_blk(&self) -> &[VirtioBlkConfigToml] {
        &self.virtio_blk
    }

    pub fn cpuid(&self) -> &CpuidConfigToml {
        &self.cpuid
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

    pub fn snapshot(&self) -> Option<&SnapshotToml> {
        self.snapshot.as_ref()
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
total_mem_size = 0x8000000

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
    let parse = |text: &str| {
        basic_toml::from_str::<KMiriConfigToml>(&format!("total_mem_size = 0x8000000\n{text}"))
    };
    let config = parse("").unwrap();
    assert_eq!(config.irq().tick_interval_basic_blocks(), 0);
    assert_eq!(config.clock().nanos_per_basic_block(), 1);

    let config = parse(
        r#"
[clock]
nanos_per_basic_block = 100

[irq]
tick_interval_basic_blocks = 8
inject_at_basic_blocks = [12, 20]
random_injection_rate = 0.25
random_seed = 7
trace = true

[[irq.inject]]
function = "f"
block = 0

[[irq.inject]]
source = "ipi"
mode = "hold"
function = "f"
block = 0
"#,
    )
    .unwrap();
    assert_eq!(config.clock().nanos_per_basic_block(), 100);
    assert_eq!(config.irq().tick_interval_basic_blocks(), 8);
    assert_eq!(config.irq().inject_at_basic_blocks(), [12, 20]);
    assert_eq!(config.irq().random_injection_rate(), 0.25);
    assert_eq!(config.irq().random_seed(), 7);
    assert_eq!(config.irq().inject()[0].source, IrqSource::Timer);
    assert_eq!(config.irq().inject()[1].source, IrqSource::Ipi);
    assert!(config.irq().trace());

    // Keys and sections that are gone.
    for text in ["[irq]\nenabled = true\n", "[clint]\nbase_addr = 0x2000000\n"] {
        assert!(parse(text).unwrap_err().to_string().contains("unknown field"));
    }
}

/// Only the timer is raised by the config: a line or an IPI can only be held
/// back.
#[test]
fn irq_raises_only_the_timer() {
    let dir = std::env::temp_dir().join(format!("kmiri-irq-raise-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let config = |text: &str| {
        let path = dir.join("kmiri.toml");
        let device = "[[virtio_mmio_empty]]\nbase_addr = 0x10001000\nirq = 5\n";
        fs::write(&path, format!("total_mem_size = 0x1000000\n{text}{device}")).unwrap();
        KMiriConfigToml::new(&path)
    };
    let entry = "[[irq.inject]]\nfunction = \"f\"\nblock = 0\n";
    let line =
        "an interrupt that no device raised cannot arrive, so `source = 5` needs `mode = \"hold\"`";
    for text in [format!("{entry}source = 5\n"), format!("{entry}source = 5\nmode = \"raise\"\n")] {
        let err = config(&text).unwrap_err();
        assert!(err.contains(line), "{err}");
    }
    let ipi = "so `source = \"ipi\"` needs `mode = \"hold\"`";
    let err = config(&format!("{entry}source = \"ipi\"\n")).unwrap_err();
    assert!(err.contains(ipi), "{err}");
    // Nor can random injections be of anything else.
    assert!(config("[irq]\nrandom_sources = [5]\n").unwrap_err().contains("unknown field"));
    let held = config(&format!("{entry}source = 5\nmode = \"hold\"\n")).unwrap();
    assert_eq!(held.irq().inject()[0].source, IrqSource::Line(5));
    fs::remove_dir_all(&dir).unwrap();
}
