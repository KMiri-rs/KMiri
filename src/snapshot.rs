//! Runs that share their beginning (`[snapshot]` in the KMiri config).
//!
//! Booting a kernel takes most of a run, and many runs differ only in what
//! happens after it. Such runs can be the *branches* of one *base* run: it
//! executes the program up to a point, and there the process forks, once for
//! each branch. A branch has the whole state of the interpreter as it was at
//! that point, takes its own settings, and goes on by itself.
//!
//! There are two kinds of points:
//!
//! - One point for all branches, given as `[[irq.inject]]` gives one (the
//!   `occurrence`-th time that a CPU is there, whatever its interrupt state), or
//!   with `user = true` where the kernel first returns to user mode. The
//!   `[[snapshot.branch]]` tables say what is different in each. The base run
//!   ends there.
//! - With `each_inject = true`, the points of the `[[irq.inject]]` entries: each
//!   entry is a branch, which starts where the entry is due and in which it is
//!   the only one. The base run goes on without the interrupt.
//!
//! A branch takes the same steps as a run that is alone from the start and gets
//! the settings of the branch at the same point. `only = "<branch>"` is that run:
//! nothing forks. With `each_inject`, whose branches are `inject-0`, `inject-1`
//! and so on, in the order of the `[[irq.inject]]` entries, it is as if the config
//! had that entry alone. `steps` records what is needed to compare them.
//!
//! What a forked process would still share with the others is given to each
//! anew or is not allowed:
//!
//! - The simulated physical memory is a file that is mapped shared, also where
//!   the machine maps a frame twice: the branch gets a copy, mapped at the same
//!   host addresses (`mirch::own_physical_mem`).
//! - Its output goes to a file of its own. Only the base run writes the log of
//!   the interpreter itself (`miri_debugger.log`).
//! - The incremental cache of the compiler: no process of such a run commits it.
//! - Files, sockets and clocks of the host (`-Zmiri-disable-isolation`), native
//!   libraries, a screendump file, other threads of the interpreter
//!   (`-Zmiri-many-seeds`, the debugger): refused at the start (`unsupported`,
//!   and `check` for what is in the config).

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Write;
use std::num::NonZeroI32;
use std::path::PathBuf;
use std::sync::Mutex;

use rand::SeedableRng;
use rand::rngs::StdRng;
use rustc_data_structures::fx::FxHashMap;
use rustc_middle::ty::print::with_no_trimmed_paths;
use rustc_middle::ty::{Instance, TyCtxt};
use rustc_span::fatal_error::FatalErrorMarker;
use serde::Deserialize;

use crate::mirch::IrqInjectToml;
use crate::*;

/// `[snapshot]`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotToml {
    /// The point, as in `[[smp.switch]]`: before statement `statement` of basic
    /// block `block` of a function whose name contains `function`.
    #[serde(default)]
    function: String,
    #[serde(default)]
    exact: bool,
    #[serde(default)]
    within: Option<String>,
    #[serde(default)]
    block: Option<u32>,
    #[serde(default)]
    statement: usize,
    #[serde(default = "one")]
    occurrence: u64,
    /// The point is where the kernel returns to user mode.
    #[serde(default)]
    user: bool,
    /// Each `[[irq.inject]]` entry is a branch, from where it is due.
    #[serde(default)]
    each_inject: bool,
    /// Where the output of each branch goes: `<dir>/<branch>.log`, and a line
    /// for each in `<dir>/results.tsv`: how it ended, `collected_ms`, and the
    /// basic block at which it started. The last line is the base run's, whose exit
    /// status there does not count the branches'. `collected_ms` is not how long
    /// the branch ran: it is the time from its start until the base run found that
    /// it had ended, which it looks for only while it waits: when `jobs`
    /// branches run, and when its own run is over. In the base run's line it is how long that
    /// ran, with the waits for branches meanwhile. A relative path is taken from the
    /// directory of the configuration file. Without it, the base run prints
    /// the output of a branch, both streams on standard error, when the branch ends.
    #[serde(default)]
    pub dir: Option<PathBuf>,
    /// The most branches that run at a time.
    #[serde(default = "one")]
    jobs: u64,
    /// A branch that runs for longer is ended.
    #[serde(default)]
    timeout_secs: Option<u32>,
    /// Do not fork: run this branch alone, from the start.
    #[serde(default)]
    only: Option<String>,
    /// Every so many basic blocks, write a hash of the steps up to there to
    /// `<dir>/<branch>.steps`, and at the end one of the memory.
    #[serde(default)]
    steps: u64,
    #[serde(default)]
    branch: Vec<BranchToml>,
}

/// `[[snapshot.branch]]`: what is different in the branch from the point on.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BranchToml {
    name: String,
    /// The random choices of the interpreter itself start anew from this seed
    /// (`-Zmiri-seed`): whether a weak compare-exchange fails, which store a
    /// weak atomic load reads, whether an address is used again, and so on.
    /// Those of the next CPU and of the interrupts have seeds of their own.
    #[serde(default)]
    seed: Option<u64>,
    /// The random choices of the next CPU start anew from this seed
    /// (`[smp] seed`).
    #[serde(default)]
    smp_seed: Option<u64>,
    /// So do those of the random interrupts (`[irq] random_seed`).
    #[serde(default)]
    irq_seed: Option<u64>,
    /// More `[[irq.inject]]` entries. They count and hold from the point on.
    #[serde(default)]
    inject: Vec<IrqInjectToml>,
    /// The user program that the kernel starts: of the programs that may start
    /// anywhere (`kern_miri_u_addr` with `usize::MAX`), the one whose name
    /// contains this. It is an error if none starts in the branch.
    #[serde(default)]
    program: Option<String>,
}

fn one() -> u64 {
    1
}

impl SnapshotToml {
    /// Whether each `[[irq.inject]]` entry that is due forks.
    pub fn forks_each_inject(&self) -> bool {
        self.each_inject && self.only.is_none()
    }

    /// The `[[irq.inject]]` entry that is the branch to run alone.
    pub fn only_inject(&self) -> Option<usize> {
        let only = self.only.as_ref().filter(|_| self.each_inject)?;
        only.strip_prefix(INJECT)?.parse().ok()
    }

    /// The `[[irq.inject]]` entries of the branches.
    pub fn injects(&self) -> impl Iterator<Item = &IrqInjectToml> {
        self.branch.iter().flat_map(|branch| &branch.inject)
    }

    /// Whether the config makes sense, with its `[[irq.inject]]` entries, the
    /// number of CPUs and whether it injects at random.
    pub fn check(
        &self,
        injects: &[IrqInjectToml],
        num_cpus: usize,
        random_irqs: bool,
    ) -> Result<(), String> {
        let err = |what: &str| Err(what.to_owned());
        let point = !self.function.is_empty()
            || self.block.is_some()
            || self.exact
            || self.within.is_some()
            || self.statement != 0;
        if usize::from(point) + usize::from(self.user) + usize::from(self.each_inject) != 1 {
            return err(
                "the point is either `function` with `block`, or `user = true`, or `each_inject = true`",
            );
        }
        if point && (self.function.is_empty() || self.block.is_none()) {
            return err("a point in a function needs `function` and `block`");
        }
        if self.within.as_ref().is_some_and(|within| within.is_empty()) {
            return err("`within` must not be empty");
        }
        if self.occurrence == 0 || self.jobs == 0 || self.timeout_secs == Some(0) {
            return err("`occurrence`, `jobs` and `timeout_secs` are at least 1");
        }
        if self.steps != 0 && self.dir.is_none() {
            return err("`steps` needs a `dir`");
        }
        if self.each_inject {
            if self.occurrence != 1 || !self.branch.is_empty() {
                return err(
                    "with `each_inject` the `[[irq.inject]]` entries say what the branches are: no `occurrence` or `[[snapshot.branch]]`",
                );
            }
            let Some(first) = injects.first() else {
                return err("`each_inject` needs `[[irq.inject]]` entries");
            };
            // The base run holds interrupts back for all of them, which must be
            // what each of them does alone.
            if injects.iter().any(|inject| {
                inject.mode != first.mode
                    || inject.mode == mirch::IrqInjectMode::Hold
                        && (inject.source, inject.max_hold_steps)
                            != (first.source, first.max_hold_steps)
            }) {
                return err(
                    "with `each_inject` the `[[irq.inject]]` entries have one `mode`, and with `hold` one `source` and one `max_hold_steps`: the base run holds back for all of them",
                );
            }
            return match &self.only {
                Some(only) if !(0..injects.len()).any(|i| inject_branch(i) == *only) =>
                    Err(format!("`only`: there is no `[[irq.inject]]` entry for `{only}`")),
                _ => Ok(()),
            };
        }
        if self.branch.is_empty() {
            return err("no `[[snapshot.branch]]`");
        }
        for (i, branch) in self.branch.iter().enumerate() {
            let name = &branch.name;
            if name.is_empty()
                || name.starts_with('.')
                || !name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
                || name == BASE
            {
                return Err(format!(
                    "the name of a branch, `{name}`, is made of letters, digits, `-`, `_` and `.`, and is not `{BASE}`"
                ));
            }
            if self.branch[..i].iter().any(|other| other.name == *name) {
                return Err(format!("two branches are called `{name}`"));
            }
            if branch.smp_seed.is_some() && num_cpus == 1 {
                return Err(format!("`smp_seed` of `{name}` changes nothing with one CPU"));
            }
            if branch.irq_seed.is_some() && !random_irqs {
                return Err(format!(
                    "`irq_seed` of `{name}` changes nothing without `[irq] random_injection_rate`"
                ));
            }
        }
        if let Some(only) = &self.only
            && !self.branch.iter().any(|branch| branch.name == *only)
        {
            return Err(format!("`only`: no branch is called `{only}`"));
        }
        Ok(())
    }
}

/// What the options of the interpreter ask for that branches would share.
pub fn unsupported(config: &MiriConfig, many_seeds: bool, threads: bool) -> Option<&'static str> {
    [
        (!cfg!(target_os = "linux"), "it needs a Linux host"),
        (many_seeds, "`-Zmiri-many-seeds` has several interpreters in one process"),
        (threads, "the compiler has more than one thread (`-Zthreads`)"),
        (config.genmc_config.is_some(), "GenMC explores executions itself (`-Zmiri-genmc`)"),
        (config.debugger, "the debugger is a thread of its own"),
        (!config.native_lib.is_empty(), "native libraries have state of their own (`-Zmiri-native-lib`)"),
        (
            config.isolated_op == IsolatedOp::Allow,
            "the branches would share the files and sockets of the host (`-Zmiri-disable-isolation`)",
        ),
        (config.measureme_out.is_some(), "the branches would write one profile (`-Zmiri-measureme`)"),
        (std::env::var_os("MIRI_TRACING").is_some(), "a thread writes the trace (`MIRI_TRACING`)"),
    ]
    .into_iter()
    .find_map(|(there, why)| there.then_some(why))
}

/// The name of the base run, for its file of steps.
const BASE: &str = "base";

/// The name of the branch of an `[[irq.inject]]` entry: this and its number.
const INJECT: &str = "inject-";

fn inject_branch(i: usize) -> String {
    format!("{INJECT}{i}")
}

/// A branch that runs, in the base run.
struct Child {
    name: String,
    /// Where its output goes, if not to `dir`.
    output: Option<File>,
    started: std::time::Instant,
    block: u64,
}

/// This process, as part of a run with branches.
#[derive(Default)]
struct Process {
    /// This is a branch.
    branch: bool,
    /// The branches that run, by process.
    children: BTreeMap<i32, Child>,
    /// A branch did not end with exit status 0.
    failed: bool,
    results: Option<File>,
}

static PROCESS: Mutex<Option<Process>> = Mutex::new(None);

fn process<T>(f: impl FnOnce(&mut Process) -> T) -> T {
    f(PROCESS.lock().unwrap().get_or_insert_default())
}

/// The state of `[snapshot]` in the machine.
pub struct Snapshot<'tcx> {
    config: SnapshotToml,
    /// The point is still to come.
    pending: bool,
    reached: u64,
    /// Whether the point is in the function.
    instances: FxHashMap<Instance<'tcx>, bool>,
    /// The `[[irq.inject]]` entries whose branch started (`each_inject`).
    forked: Vec<usize>,
    /// A branch is about to start. If the run ends like this, it could not.
    starting: bool,
    steps: Option<Steps>,
}

/// The hash of the steps of a run (`steps`).
struct Steps {
    out: std::io::BufWriter<File>,
    hash: u64,
}

impl Steps {
    fn open(config: &SnapshotToml, name: &str) -> std::io::BufWriter<File> {
        let path = config.dir.as_ref().unwrap().join(format!("{name}.steps"));
        let file = File::create(&path)
            .unwrap_or_else(|err| panic!("cannot create `{}`: {err}", path.display()));
        std::io::BufWriter::new(file)
    }

    fn add(&mut self, value: u64) {
        self.hash = (self.hash.rotate_left(5) ^ value).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl<'tcx> Snapshot<'tcx> {
    pub fn new(config: &SnapshotToml) -> Self {
        let name = config.only.as_deref().unwrap_or(BASE);
        let steps = (config.steps != 0).then(|| Steps { out: Steps::open(config, name), hash: 0 });
        Snapshot {
            config: config.clone(),
            pending: !config.each_inject,
            reached: 0,
            instances: FxHashMap::default(),
            forked: Vec::new(),
            starting: false,
            steps,
        }
    }
}

/// Before each terminator: adds it to the hash of the steps.
pub(crate) fn record_step<'tcx>(ecx: &mut MiriInterpCx<'tcx>) {
    if ecx.machine.snapshot.as_ref().is_none_or(|snapshot| snapshot.steps.is_none()) {
        return;
    }
    let machine = &ecx.machine;
    let (count, time) = (machine.basic_block_count, machine.time_now());
    let thread = u64::from(machine.threads.active_thread().to_u32());
    let cpu = machine.threads.active_cpu as u64;
    let frame = ecx.frame();
    let function = ecx.tcx.def_path_hash(frame.instance().def_id()).0.to_smaller_hash().as_u64();
    let block = frame.current_loc().left().map_or(u64::MAX, |loc| loc.block.as_u32().into());
    let snapshot = ecx.machine.snapshot.as_mut().unwrap();
    let steps = snapshot.steps.as_mut().unwrap();
    for value in [thread, cpu, function, block, time] {
        steps.add(value);
    }
    if count.is_multiple_of(snapshot.config.steps) {
        writeln!(steps.out, "{count} {:016x}", steps.hash).unwrap();
    }
}

/// The run is over: ends the hash of the steps, with one of the simulated
/// physical memory. Returns what of `[snapshot]` did not come to pass.
pub(crate) fn execution_ended<'tcx>(ecx: &mut MiriInterpCx<'tcx>) -> Option<&'static str> {
    let count = ecx.machine.basic_block_count;
    let snapshot = ecx.machine.snapshot.as_mut()?;
    if snapshot.config.forks_each_inject() && !snapshot.starting && !process(|p| p.branch) {
        for i in 0..ecx.machine.irq_config.inject().len() {
            if !snapshot.forked.contains(&i) {
                eprintln!("KMiri snapshot: branch={} action=not-reached", inject_branch(i));
            }
        }
    }
    if let Some(steps) = &mut snapshot.steps {
        writeln!(steps.out, "end {count} {:016x}", steps.hash).unwrap();
        steps.hash = 0;
        mirch::for_each_used_page(|paddr, words| {
            steps.add(paddr);
            for &word in words {
                steps.add(word);
            }
        });
        writeln!(steps.out, "memory {:016x}", steps.hash).unwrap();
        steps.out.flush().unwrap();
    }
    if snapshot.pending {
        Some("the run ended before it reached the point of `[snapshot]`")
    } else if ecx.machine.user_flows.program_missed() {
        Some("the run ended and never started the `program` of its `[[snapshot.branch]]`")
    } else {
        None
    }
}

/// Runs after each step of the context on the active CPU, before the
/// interrupts of `[[irq.inject]]`: the branches start here if this is the point.
/// `after_return` as for `irq_point_reached`.
pub(crate) fn snapshot_point_reached<'tcx>(
    ecx: &mut MiriInterpCx<'tcx>,
    after_return: bool,
) -> InterpResult<'tcx> {
    let Some(snapshot) = &mut ecx.machine.snapshot else { return interp_ok(()) };
    if !snapshot.pending || snapshot.config.user || after_return {
        return interp_ok(());
    }
    let Some(frame) = ecx.machine.threads.active_thread_stack().last() else {
        return interp_ok(());
    };
    let Some(loc) = frame.current_loc().left() else { return interp_ok(()) };
    let config = &snapshot.config;
    if config.block != Some(loc.block.as_u32()) || config.statement != loc.statement_index {
        return interp_ok(());
    }
    let name = |instance: Instance<'tcx>| with_no_trimmed_paths!(instance.to_string());
    let instance = frame.instance();
    let here = *snapshot.instances.entry(instance).or_insert_with(|| {
        let name = name(instance);
        if config.exact { name == config.function } else { name.contains(&config.function) }
    });
    if !here {
        return interp_ok(());
    }
    if let Some(within) = &config.within
        && !ecx
            .machine
            .threads
            .active_thread_stack()
            .iter()
            .any(|frame| name(frame.instance()).contains(within))
    {
        return interp_ok(());
    }
    let place = format!(
        "fn={} block={} statement={}",
        name(instance),
        loc.block.index(),
        loc.statement_index
    );
    ecx.reached(&place)
}

/// The kernel returns to user mode.
pub(crate) fn snapshot_user_mode_reached<'tcx>(ecx: &mut MiriInterpCx<'tcx>) -> InterpResult<'tcx> {
    match &ecx.machine.snapshot {
        Some(snapshot) if snapshot.pending && snapshot.config.user => ecx.reached("user"),
        _ => interp_ok(()),
    }
}

/// `[[irq.inject]]` entry `i` is due, and `each_inject` is set: starts its
/// branch. Returns whether this is it.
pub(crate) fn fork_inject<'tcx>(
    ecx: &mut MiriInterpCx<'tcx>,
    i: usize,
) -> InterpResult<'tcx, bool> {
    let branch = ecx.fork(&inject_branch(i))?;
    ecx.machine.snapshot.as_mut().unwrap().forked.push(i);
    interp_ok(branch)
}

impl<'tcx> EvalContextExt<'tcx> for crate::MiriInterpCx<'tcx> {}
trait EvalContextExt<'tcx>: crate::MiriInterpCxExt<'tcx> {
    /// A CPU is at the point: at the `occurrence`-th time, starts the branches.
    fn reached(&mut self, place: &str) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        let snapshot = this.machine.snapshot.as_mut().unwrap();
        snapshot.reached += 1;
        if snapshot.reached < snapshot.config.occurrence {
            return interp_ok(());
        }
        snapshot.pending = false;
        let SnapshotToml { only, branch: branches, .. } = snapshot.config.clone();
        eprintln!(
            "KMiri snapshot: action=taken {place} occurrence={} global_block_count={}",
            snapshot.reached, this.machine.basic_block_count,
        );
        if let Some(only) = &only {
            let branch = branches.iter().find(|branch| branch.name == *only).unwrap();
            eprintln!("KMiri snapshot: branch={only} action=alone");
            return this.take_settings(branch);
        }
        for branch in &branches {
            if this.fork(&branch.name)? {
                return this.take_settings(branch);
            }
        }
        // `run` waits for them.
        throw_machine_stop!(TerminationInfo::Exit { exit_code: 0, leak_check: false })
    }

    /// The run goes on as `branch`.
    fn take_settings(&mut self, branch: &BranchToml) -> InterpResult<'tcx> {
        let machine = &mut self.eval_context_mut().machine;
        if let Some(seed) = branch.seed {
            *machine.rng.get_mut() = StdRng::seed_from_u64(seed);
        }
        if let Some(seed) = branch.smp_seed {
            machine.smp_rng = StdRng::seed_from_u64(seed);
        }
        if let Some(seed) = branch.irq_seed {
            machine.irq_rng = StdRng::seed_from_u64(seed);
        }
        if !branch.inject.is_empty() {
            machine.irq_config.add_injects(&branch.inject);
            machine.irq_points.injects_added(&machine.irq_config);
        }
        if let Some(program) = &branch.program {
            machine.user_flows.start_program(program);
        }
        interp_ok(())
    }

    /// Forks, once fewer than `jobs` branches run. Returns whether this is the
    /// new process, the branch `name`.
    #[cfg(target_os = "linux")]
    fn fork(&mut self, name: &str) -> InterpResult<'tcx, bool> {
        let this = self.eval_context_mut();
        let block = this.machine.basic_block_count;
        let snapshot = this.machine.snapshot.as_mut().unwrap();
        snapshot.starting = true;
        let config = snapshot.config.clone();
        while process(|p| p.children.len() as u64) >= config.jobs {
            wait_for_branch();
        }
        if rustc_const_eval::CTRL_C_RECEIVED.load(std::sync::atomic::Ordering::Relaxed) {
            throw_machine_stop!(TerminationInfo::Interrupted);
        }
        let failed = |what: &str| {
            let err = std::io::Error::last_os_error();
            err_machine_stop!(TerminationInfo::Abort(format!(
                "`[snapshot]`: cannot start the branch `{name}`: {what}: {err}"
            )))
        };
        let output = match &config.dir {
            Some(dir) => File::create(dir.join(format!("{name}.log"))).ok(),
            None => {
                // SAFETY: a new file, which nothing else owns.
                let fd = unsafe { libc::memfd_create(c"kmiri-branch".as_ptr(), libc::MFD_CLOEXEC) };
                (fd >= 0).then(|| unsafe { std::os::fd::FromRawFd::from_raw_fd(fd) })
            }
        };
        let Some(output) = output else { do yeet failed("its output") };
        // What is buffered is written once, by this process.
        std::io::stdout().flush().unwrap();
        if let Some(steps) = &mut this.machine.snapshot.as_mut().unwrap().steps {
            steps.out.flush().unwrap();
        }
        let mut ready = [0; 2];
        // SAFETY: the interpreter runs in one thread, and the others of the
        // process only wait (`unsupported`), so the child has all it needs. It
        // never returns to what the other threads had (`run`).
        let base = unsafe { libc::getpid() };
        let pid = unsafe {
            if libc::pipe2(ready.as_mut_ptr(), libc::O_CLOEXEC) != 0 {
                do yeet failed("pipe");
            }
            libc::fork()
        };
        if pid < 0 {
            do yeet failed("fork");
        }
        if pid != 0 {
            // This process must not write to the simulated memory until the
            // branch has its copy.
            let mut byte = 0u8;
            // SAFETY: the descriptors are those of the pipe.
            let copied = unsafe {
                libc::close(ready[1]);
                let n = loop {
                    let n = libc::read(ready[0], (&raw mut byte).cast(), 1);
                    if n >= 0 || *libc::__errno_location() != libc::EINTR {
                        break n;
                    }
                };
                libc::close(ready[0]);
                n == 1
            };
            if !copied {
                do yeet failed("copying the simulated memory");
            }
            let started = std::time::Instant::now();
            let output = config.dir.is_none().then_some(output);
            process(|p| {
                p.children.insert(pid, Child { name: name.to_owned(), output, started, block });
            });
            eprintln!("KMiri snapshot: branch={name} action=started global_block_count={block}");
            this.machine.snapshot.as_mut().unwrap().starting = false;
            return interp_ok(false);
        }
        // SAFETY: this process has one thread.
        unsafe {
            // It ends with the base run, and an interrupt from the keyboard ends it.
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            if libc::getppid() != base {
                libc::_exit(1);
            }
            libc::signal(libc::SIGINT, libc::SIG_DFL);
            if let Some(secs) = config.timeout_secs {
                libc::signal(libc::SIGALRM, libc::SIG_DFL);
                libc::alarm(secs);
            }
            let fd = std::os::fd::AsRawFd::as_raw_fd(&output);
            if libc::dup2(fd, 1) < 0 || libc::dup2(fd, 2) < 0 {
                libc::_exit(1);
            }
        }
        process(|p| *p = Process { branch: true, ..Default::default() });
        crate::debugger::debugger_log_off();
        let snapshot = this.machine.snapshot.as_mut().unwrap();
        snapshot.starting = false;
        if let Some(steps) = &mut snapshot.steps {
            steps.out = Steps::open(&config, name);
        }
        if let Err(err) = mirch::own_physical_mem() {
            eprintln!("error: `[snapshot]`: cannot copy the simulated memory: {err}");
            unsafe { libc::_exit(1) };
        }
        // SAFETY: the descriptor is that of the pipe.
        unsafe {
            libc::write(ready[1], [1u8].as_ptr().cast(), 1);
            libc::close(ready[0]);
            libc::close(ready[1]);
        }
        interp_ok(true)
    }

    #[cfg(not(target_os = "linux"))]
    fn fork(&mut self, _name: &str) -> InterpResult<'tcx, bool> {
        unreachable!("see `unsupported`")
    }
}

/// Waits until a branch ends, and tells how it ended.
#[cfg(target_os = "linux")]
fn wait_for_branch() {
    use std::io::{Read, Seek};
    let mut status = 0;
    // SAFETY: `status` is written by the call.
    let pid = unsafe { libc::waitpid(-1, &mut status, 0) };
    if pid < 0 {
        let err = std::io::Error::last_os_error();
        assert!(err.kind() == std::io::ErrorKind::Interrupted, "waiting for a branch: {err}");
        return;
    }
    // Another process that this one started, if there is any, is not ours.
    let Some(Child { name, output, started, block }) = process(|p| p.children.remove(&pid)) else {
        return;
    };
    let exit = if libc::WIFEXITED(status) {
        libc::WEXITSTATUS(status).to_string()
    } else if libc::WTERMSIG(status) == libc::SIGALRM {
        "timeout".to_owned()
    } else {
        format!("signal-{}", libc::WTERMSIG(status))
    };
    eprintln!("KMiri snapshot: branch={name} action=ended exit={exit}");
    if let Some(mut output) = output {
        let mut bytes = Vec::new();
        output.rewind().and_then(|()| output.read_to_end(&mut bytes)).unwrap();
        std::io::stderr().write_all(&bytes).unwrap();
    }
    process(|p| {
        p.failed |= exit != "0";
        if let Some(results) = &mut p.results {
            let ms = started.elapsed().as_millis();
            writeln!(results, "{name}\t{exit}\t{ms}\t{block}").unwrap();
        }
    });
}

#[cfg(not(target_os = "linux"))]
fn wait_for_branch() {
    unreachable!("see `unsupported`")
}

/// Runs `eval`, an execution whose config has the `[snapshot]` `config`. In a branch this
/// does not return: the process ends, as nothing of the compiler around it is
/// its own. The base run waits for its branches; its result is an error if it, or
/// one of them, had one.
pub fn run<'tcx>(
    tcx: TyCtxt<'tcx>,
    config: &SnapshotToml,
    eval: impl FnOnce() -> Result<(), NonZeroI32>,
) -> Result<(), NonZeroI32> {
    if let Some(dir) = &config.dir {
        let create = || {
            std::fs::create_dir_all(dir)?;
            if config.only.is_none() {
                let mut results = File::create(dir.join("results.tsv"))?;
                writeln!(results, "branch\texit\tcollected_ms\tblock")?;
                process(|p| p.results = Some(results));
            }
            std::io::Result::Ok(())
        };
        if let Err(err) = create() {
            tcx.dcx().fatal(format!("`[snapshot]`: cannot write to `{}`: {err}", dir.display()));
        }
    }
    let started = std::time::Instant::now();
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(eval));
    // As the driver would end the process.
    let code = match &res {
        Ok(_) if tcx.dcx().has_errors().is_some() => rustc_driver::EXIT_FAILURE,
        Ok(res) => res.map_or_else(NonZeroI32::get, |()| 0),
        Err(payload) if payload.is::<FatalErrorMarker>() => rustc_driver::EXIT_FAILURE,
        Err(_) => 101,
    };
    let ran = started.elapsed().as_millis();
    if process(|p| p.branch) {
        if code == 0 || tcx.dcx().has_errors().is_some() {
            tcx.sess.finish_diagnostics();
        }
        std::io::stdout().flush().unwrap();
        #[cfg(unix)]
        // SAFETY: ends the process.
        unsafe {
            libc::_exit(code)
        }
        #[cfg(not(unix))]
        std::process::exit(code)
    }
    while process(|p| !p.children.is_empty()) {
        wait_for_branch();
    }
    process(|p| {
        if let Some(results) = &mut p.results {
            writeln!(results, "{BASE}\t{code}\t{ran}\t0").unwrap();
        }
    });
    let res = res.unwrap_or_else(|payload| std::panic::resume_unwind(payload));
    if process(|p| p.failed) { res.and(Err(NonZeroI32::new(1).unwrap())) } else { res }
}
