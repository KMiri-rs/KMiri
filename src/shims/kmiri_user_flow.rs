//! KMiri: user programs that are Rust functions.
//!
//! Like a program of steps (`kmiri_user.rs`), such a program runs where the
//! port layer of a kernel calls `kern_miri_user_step(ctx, pos, why)`, and the
//! kernel sees the same of it: the two values, where the program goes on and
//! why it entered the kernel, are those of `kmiri_user.rs`. The program itself
//! is Rust that KMiri interprets, on a stack of its own: a *user flow*, a
//! thread of the interpreter that no kernel context switch reaches. It runs on
//! the CPU that entered user mode until it needs the kernel. There it stops
//! with its frames as they are,
//! `kern_miri_user_step` returns to the kernel, and the next call that resumes
//! it goes on at that point.
//!
//! # The program counter
//!
//! Each stop gets a number that is never used again, and `pos.pc` is its
//! address (`LABEL_BASE + number * LABEL_STEP`, and `LABEL_DONE` more after a
//! system call). The kernel does with it what it does with a program counter:
//!
//! - it resumes there: the flow goes on, with the result of its system call;
//! - it moves it back onto the system call: the flow stays stopped, and the
//!   same call is made again;
//! - it copies it for another context (fork, clone): that context starts a new
//!   flow, with the function that the program named for the child before the
//!   call (`kern_miri_u_child`). The data of that function was copied then, so
//!   the child has the values the parent had, however late it first runs;
//! - it sets it to the address of a function (`kern_miri_u_addr`): in a
//!   context that runs a program, a signal handler, which runs on top of the
//!   flow that was stopped, and which goes on there when a handler returns
//!   without a system call; in a new one, or at an address that is the entry of
//!   a program, a program that starts.
//!
//! # What is whose
//!
//! No user page table maps a flow’s private stack or Rust heap. Shared user
//! memory is reached with `kern_miri_u_load`, `kern_miri_u_store` and
//! `kern_miri_u_cas` alone, which look the address up with the rights of user
//! mode. An error of the program (a failed assertion, undefined behavior, an
//! access to memory of the kernel, a call that only the kernel may make) is
//! reported as the program's ("user program error"), not as one of the kernel.
//!
//! To the race detector the accesses of a program are those of
//! `kmiri_user.rs`: they race with non-atomic accesses of the kernel. Two
//! programs that synchronize through atomic accesses to user memory (`atomic`,
//! `kern_miri_u_cas`) are synchronized for what the kernel does for them too,
//! and so are a program and the kernel: their atomic accesses share the clocks
//! of the memory, those of the detector in an object of the kernel, and
//! `mirch/raw_clocks.rs` on untyped pages.

#[cfg(kmiri_snapshot)]
mod fork;
pub(crate) mod image;

use std::collections::BTreeMap;
use std::ops::Range;

use rustc_abi::{Align, ExternAbi, Size};
use rustc_data_structures::fx::FxHashSet;
use rustc_middle::query::TyCtxtAt;
use rustc_middle::ty::print::with_no_trimmed_paths;
use rustc_middle::ty::{self, Ty};
use rustc_target::spec::Arch;

use crate::concurrency::data_race::UserAccess;
use crate::concurrency::thread::Stack;
use crate::shims::alloc::EvalContextExt as _;
use crate::*;

/// The first address of a stop, in the user half of every machine, below the
/// addresses of `kmiri_user.rs`.
const LABEL_BASE: u64 = 0x5b00_0000;
const LABEL_END: u64 = 0x6b6c_0000;
/// The room of one stop, as an instruction: the kernel may move the program
/// counter inside it, back onto a system call instruction.
const LABEL_STEP: u64 = 16;
/// From here on in the room of a stop, the system call is over.
const LABEL_DONE: u64 = 8;
/// The addresses of functions for which the program asked for none itself.
const FUNCTION_BASE: u64 = 0x5a00_0000;
/// The stack of a flow.
const STACK_SIZE: u64 = 0x1_0000;

/// The words of `UserPosition` (`kmiri_user.rs`).
const POS_PC: u64 = 0;
const POS_SP: u64 = 1;
const POS_TLS: u64 = 2;
const POS_VALUES: u64 = 3;
/// The words of `UserEntry`: the kind, and what belongs to it.
const WHY_KIND: u64 = 0;
const WHY_WORDS: u64 = 1;
/// The kinds.
const SYSCALL: u64 = 0;
const PAGE_FAULT: u64 = 1;
const INTERRUPT: u64 = 2;
const ACCESS: u64 = 3;

/// The user flows of the machine.
#[derive(Debug, Default)]
pub struct UserFlows {
    images: image::Images,
    /// The functions with an address in user mode.
    functions: Vec<Function>,
    /// Of the programs that may start anywhere (`Function::any`), the one that
    /// does is that whose name contains this (`start_program`).
    program: Option<String>,
    /// It did.
    program_started: bool,
    flows: Vec<Flow>,
    /// The flows of each user context: the program, and the handlers on top of
    /// it, the one that runs last.
    contexts: BTreeMap<u64, Vec<usize>>,
    /// The functions of children that have not run yet, by the stop of the
    /// system call that made them.
    children: BTreeMap<u64, Child>,
    /// Kernel-authorized thread starts keyed by (context, stopped call).
    threads: BTreeMap<(u64, u64), usize>,
    /// Guest addresses of inherited private objects, indexed by the new
    /// allocation identity. The interpreter backing is distinct in each child.
    #[cfg(kmiri_snapshot)]
    pub(crate) inherited: rustc_data_structures::fx::FxHashMap<AllocId, u64>,
    /// How many stops there were.
    labels: u64,
    /// For each CPU in user mode, how it got there.
    entered: BTreeMap<usize, Entered>,
    /// KMiri accesses user memory for the program.
    pub(crate) accessing: bool,
    /// The stacks of flows that are over.
    free_stacks: Vec<Pointer>,
    /// The memory from which flows start.
    own: FxHashSet<AllocId>,
}

#[derive(Debug)]
struct Function {
    addr: u64,
    func: Pointer,
    /// The program that a context starts which the kernel resumes at an
    /// address that KMiri does not know.
    any: bool,
    /// It is the entry of a program.
    entry: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct Child {
    func: Pointer,
    data: Pointer,
}

pub enum UserStart {
    Legacy(Child),
    Image(Pointer),
}

#[derive(Debug)]
struct Flow {
    thread: ThreadId,
    /// Its stack, and the addresses of that.
    stack_ptr: Pointer,
    stack: Range<u64>,
    /// Index of the initial flow. Only that entry owns process resources.
    process: usize,
    /// Runtime globals declared in the .kmiri_process section.
    process_globals: FxHashSet<AllocId>,
    /// Interpreter-side Rust buffers shared by threads of this process.
    heap: FxHashSet<AllocId>,
    /// The stop it is at.
    label: u64,
    stop: Stop,
    /// See `user_flow_arrives`.
    arrives: bool,
    /// The function of the child of the next system call.
    child: Option<Child>,
}

#[derive(Debug)]
pub enum Stop {
    Running,
    /// In a system call; the kernel's four result registers go to `ret`.
    /// `again` is the call that the kernel asked for in its place, before which
    /// an interrupt arrived.
    Call { nr: u64, args: [u64; 6], ret: Pointer, again: Option<[u64; 7]> },
    /// At an access to user memory that is still to be made.
    Access(Access),
    /// An interrupt came.
    Interrupted,
}

/// An access of a user program to user memory.
#[derive(Debug, Clone)]
pub struct Access {
    pub addr: u64,
    pub len: u64,
    pub what: What,
    /// An atomic access, by which programs synchronize: a load acquires what
    /// the store that it reads from released.
    pub atomic: bool,
}

#[derive(Debug, Clone)]
pub enum What {
    /// Where the bytes go.
    Load(Pointer),
    Store(Vec<u8>),
    /// Compare and swap; `found` gets the bytes that were there.
    Cas { old: Vec<u8>, new: Vec<u8>, found: Pointer },
}

/// The call of `kern_miri_user_step` that a CPU in user mode returns from.
#[derive(Debug)]
struct Entered {
    tls: u64,
    kernel: ThreadId,
    flow: usize,
    pos: Pointer,
    why: Pointer,
}

/// Why user mode ends, for the kernel.
pub enum Event {
    Syscall([u64; 7]),
    PageFault { addr: u64, write: bool, present: bool },
    Interrupt(mirch::IrqSource),
    Access { addr: u64, len: u64, write: bool },
}

impl UserFlows {
    /// Whether a program of this machine is a Rust function.
    pub(crate) fn in_use(&self) -> bool {
        self.images.enabled() || !self.functions.is_empty()
    }

    /// Of the programs that may start anywhere, the one whose name contains
    /// `program` does from now on.
    pub(crate) fn start_program(&mut self, program: &str) {
        self.program = Some(program.to_owned());
        self.program_started = false;
    }

    /// Whether `start_program` had no effect: no such program started.
    pub(crate) fn program_missed(&self) -> bool {
        self.program.is_some() && !self.program_started
    }

    /// The flow that CPU `cpu` runs, if `thread`, which runs on it, is one.
    fn running(&self, cpu: usize, thread: ThreadId) -> Option<usize> {
        self.entered.get(&cpu).map(|e| e.flow).filter(|&k| self.flows[k].thread == thread)
    }

    pub(crate) fn process_thread(&self, cpu: usize, tid: ThreadId) -> Option<ThreadId> {
        let k = self.running(cpu, tid)?;
        Some(self.flows[self.flows[k].process].thread)
    }

    pub(crate) fn register_global(&mut self, cpu: usize, tid: ThreadId, id: AllocId) {
        let k = self.running(cpu, tid).unwrap();
        let owner = self.flows[k].process;
        self.flows[owner].process_globals.insert(id);
    }

    fn new_label(&mut self) -> u64 {
        self.labels += 1;
        self.labels
    }
}

impl VisitProvenance for UserFlows {
    fn visit_provenance(&self, visit: &mut VisitWith<'_>) {
        self.images.visit_provenance(visit);
        for stack in &self.free_stacks {
            stack.visit_provenance(visit);
        }
        for f in &self.functions {
            f.func.visit_provenance(visit);
        }
        for child in self.children.values().chain(self.flows.iter().filter_map(|f| f.child.as_ref())) {
            child.func.visit_provenance(visit);
            child.data.visit_provenance(visit);
        }
        for flow in &self.flows {
            flow.stack_ptr.visit_provenance(visit);
            match &flow.stop {
                Stop::Call { ret, .. } => ret.visit_provenance(visit),
                Stop::Access(Access { what: What::Load(dst) | What::Cas { found: dst, .. }, .. }) =>
                    dst.visit_provenance(visit),
                _ => {}
            }
        }
        for e in self.entered.values() {
            e.pos.visit_provenance(visit);
            e.why.visit_provenance(visit);
        }
    }
}

/// The active thread accesses `alloc_id`, at `addr`. A flow may only do so to
/// its own stack and heap, interpreter-provided inputs, and constants.
pub fn check_user_flow_memory<'tcx>(
    tcx: TyCtxtAt<'tcx>,
    machine: &MiriMachine<'tcx>,
    alloc_id: AllocId,
    addr: u64,
) -> InterpResult<'tcx> {
    let flows = &machine.user_flows;
    if flows.entered.is_empty() || flows.accessing {
        return interp_ok(());
    }
    let threads = &machine.threads;
    let Some(k) = flows.running(threads.active_cpu, threads.active_thread()) else {
        return interp_ok(());
    };
    #[cfg(kmiri_snapshot)]
    if flows.inherited.contains_key(&alloc_id)
        && threads.active_thread_ref().live_stack_vaddrs.borrow().contains_key(&alloc_id)
    {
        return interp_ok(());
    }
    let owner = flows.flows[k].process;
    if flows.flows[k].stack.contains(&addr)
        || flows.images.owns(owner, alloc_id)
        || flows.flows[owner].heap.contains(&alloc_id)
        || flows.flows[owner].process_globals.contains(&alloc_id)
        || flows.flows.iter().any(|f| {
            f.process == owner && f.thread != threads.active_thread()
                && threads.thread_ref(f.thread).live_stack_vaddrs.borrow().contains_key(&alloc_id)
        })
        || flows.own.contains(&alloc_id)
        || tcx.try_get_global_alloc(alloc_id).is_some_and(|alloc| {
            alloc.mutability(*tcx, ty::TypingEnv::fully_monomorphized()).is_not()
        })
    {
        return interp_ok(());
    }
    if let Some(owner) = threads.tls_owner(alloc_id) {
        if owner == threads.active_thread() {
            return interp_ok(());
        }
        throw_machine_stop!(TerminationInfo::UserProgram(
            "access to thread-local storage of another thread".into()
        ));
    }
    if flows.flows.iter().any(|flow| flow.heap.contains(&alloc_id)) {
        throw_machine_stop!(TerminationInfo::UserProgram(
            "access to the private heap of another user flow".into()
        ));
    }
    throw_machine_stop!(TerminationInfo::UserProgram(format!(
        "it accesses {addr:#x}, which is memory of the kernel"
    )))
}

fn label_pc(label: u64) -> u64 {
    LABEL_BASE + label * LABEL_STEP
}

impl<'tcx> EvalContextExt<'tcx> for crate::MiriInterpCx<'tcx> {}
pub trait EvalContextExt<'tcx>: crate::MiriInterpCxExt<'tcx> {
    /// Whether the active thread is a user flow.
    fn in_user_flow(&self) -> bool {
        let this = self.eval_context_ref();
        let threads = &this.machine.threads;
        this.machine.user_flows.running(threads.active_cpu, threads.active_thread()).is_some()
    }

    fn uf_read<const N: usize>(&self, array: Pointer, n: u64) -> InterpResult<'tcx, [u64; N]> {
        let this = self.eval_context_ref();
        let mut words = [0; N];
        for (i, word) in words.iter_mut().enumerate() {
            let ptr = array.wrapping_offset(this.pointer_size() * (n + i as u64), this);
            *word = this.read_target_usize(&this.ptr_to_mplace(ptr, this.machine.layouts.usize))?;
        }
        interp_ok(words)
    }

    fn uf_write(&mut self, array: Pointer, n: u64, words: &[u64]) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        for (i, &word) in words.iter().enumerate() {
            let ptr = array.wrapping_offset(this.pointer_size() * (n + i as u64), this);
            let place = this.ptr_to_mplace(ptr, this.machine.layouts.usize);
            this.write_scalar(Scalar::from_target_usize(word, this), &place)?;
        }
        interp_ok(())
    }

    /// Flows may read the allocation of `ptr`.
    fn user_own(&mut self, ptr: Pointer) {
        let this = self.eval_context_mut();
        let own = ptr.provenance.and_then(|prov| prov.get_alloc_id());
        this.machine.user_flows.own.extend(own);
    }

    /// `kern_miri_user_step` for a program that is a Rust function.
    fn user_flow_step(
        &mut self,
        ctx: u64,
        pos: Pointer,
        why: Pointer,
    ) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        let cpu = this.machine.threads.active_cpu;
        if this.machine.irqs.cpus[cpu].enabled {
            throw_machine_stop!(TerminationInfo::Abort(
                "`kern_miri_user_step`: interrupts are on; the kernel returns to user mode with interrupts off, and an interrupt that arrives there makes the call return".to_string()
            ));
        }
        // The kernel is done with the last interrupt of user mode.
        let thread = this.machine.threads.active_thread();
        this.machine.user_irqs.remove(&thread);
        // The kernel returns to user mode: its references to user memory end.
        this.end_user_views()?;
        let [pc] = this.uf_read(pos, POS_PC)?;
        if this.machine.user_flows.images.enabled() && image::start(this, ctx, pc, pos, why)? {
            return interp_ok(());
        }
        if (LABEL_BASE..LABEL_END).contains(&pc) {
            let label = (pc - LABEL_BASE) / LABEL_STEP;
            let done = (pc - LABEL_BASE) % LABEL_STEP >= LABEL_DONE;
            let own = this.machine.user_flows.contexts.get(&ctx).and_then(|flows| {
                flows.iter().position(|&k| this.machine.user_flows.flows[k].label == label)
            });
            if let Some(depth) = own {
                // Handlers on top of it are over.
                let flows = this.machine.user_flows.contexts.get_mut(&ctx).unwrap();
                let over = flows.split_off(depth + 1);
                let k = flows[depth];
                this.user_flows_end(over)?;
                let flows = &this.machine.user_flows;
                flows.images.check_space(flows.flows[k].process)?;
                return this.user_flow_resume(k, done, pos, why);
            }
            let [ret] = this.uf_read(pos, POS_VALUES)?;
            if done
                && ret == 0
                && let Some(child) = this.machine.user_flows.children.remove(&label)
            {
                eprintln!("[kmiri user] flow {}: starts, a child", this.machine.user_flows.flows.len());
                // The kernel may have used the context for a program that is gone.
                let over = this.machine.user_flows.contexts.remove(&ctx).unwrap_or_default();
                this.user_flows_end(over)?;
                let owner = this.machine.user_flows.threads.remove(&(ctx, label));
                return this.user_flow_start(ctx, UserStart::Legacy(child), owner, pos, why);
            }
            throw_machine_stop!(TerminationInfo::Abort(format!(
                "the kernel resumes a user context ({ctx:#x}) at {pc:#x}, where it did not stop, and no child of a system call made there is left to start"
            )));
        }
        let flows = &this.machine.user_flows;
        let known = flows.contexts.contains_key(&ctx);
        let mut function = flows.functions.iter().find(|f| !f.any && f.addr == pc);
        if function.is_none() && !known {
            function = match &flows.program {
                Some(program) => {
                    let i = this.user_program_called(program)?;
                    Some(&flows.functions[i])
                }
                None => flows.functions.iter().find(|f| f.any),
            };
        }
        let Some(&Function { func, entry, any, .. }) = function else {
            throw_machine_stop!(TerminationInfo::Abort(format!(
                "the kernel resumes a user context ({ctx:#x}) at {pc:#x}, which is no stop of a program and the address of no function"
            )));
        };
        let handler = known && !entry && !any;
        this.machine.user_flows.program_started |= any;
        // The arguments of a handler, or what the kernel starts a program with.
        let words: [u64; 4] = this.uf_read(pos, POS_VALUES)?;
        let word = this.pointer_size();
        let data: Pointer = this
            .allocate_ptr(
                word * 4,
                Align::from_bytes(word.bytes()).unwrap(),
                MiriMemoryKind::Machine.into(),
                AllocInit::Uninit,
            )?
            .into();
        this.uf_write(data, 0, &words)?;
        this.user_own(data);
        if handler {
            // The handler ends in `rt_sigreturn`, which its return leads to:
            // where a call pushes the return address, the one that the kernel
            // pushed is gone from the stack then.
            if this.tcx.sess.target.arch == Arch::X86_64 {
                let [sp] = this.uf_read(pos, POS_SP)?;
                this.uf_write(pos, POS_SP, &[sp.wrapping_add(word.bytes())])?;
            }
        } else {
            // The program before, if there was one, is replaced.
            let over = this.machine.user_flows.contexts.remove(&ctx).unwrap_or_default();
            this.user_flows_end(over)?;
        }
        let what = match this.machine.user_flows.contexts.get(&ctx).and_then(|flows| flows.last()) {
            Some(below) => format!("a handler on flow {below}"),
            None => "a program".to_owned(),
        };
        eprintln!("[kmiri user] flow {}: starts, {what}", this.machine.user_flows.flows.len());
        this.user_flow_start(ctx, UserStart::Legacy(Child { func, data }), None, pos, why)
    }

    /// The program that may start anywhere whose name contains `program`: its
    /// place in `functions`.
    fn user_program_called(&self, program: &str) -> InterpResult<'tcx, usize> {
        let this = self.eval_context_ref();
        let mut found = Vec::new();
        for (i, f) in this.machine.user_flows.functions.iter().enumerate().filter(|(_, f)| f.any) {
            let name = with_no_trimmed_paths!(this.get_ptr_fn(f.func)?.as_instance()?.to_string());
            if name.contains(program) {
                found.push(i);
            }
        }
        match found[..] {
            [i] => interp_ok(i),
            _ =>
                throw_machine_stop!(TerminationInfo::Abort(format!(
                    "`[snapshot]`: {} of the programs that may start anywhere have a name that contains `{program}`, not one",
                    found.len()
                ))),
        }
    }

    /// The flows `over`, which are stopped, never run again.
    fn user_flows_end(&mut self, over: Vec<usize>) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        // Handlers before what they interrupted.
        for k in over.into_iter().rev() {
            let Flow { thread, stack_ptr, ref stack, .. } = this.machine.user_flows.flows[k];
            let stack = stack.clone();
            if let Some(data_race) = this.machine.data_race.as_vclocks_ref() {
                data_race.acquire_stopped(&this.machine.threads, thread);
            }
            this.end_thread_on_stack(thread, "user program", stack)?;
            this.machine.user_flows.free_stacks.push(stack_ptr);
        }
        interp_ok(())
    }

    /// Drop stopped frames before reclaiming TLS and process memory. A leader
    /// may exit while its process globals are still used by a worker.
    fn user_context_end(&mut self, ctx: u64) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        let flows = &mut this.machine.user_flows;
        let Some(over) = flows.contexts.remove(&ctx) else {
            throw_unsup_format!("exit of an unknown user context");
        };
        flows.images.clear_pending(ctx);
        let owners: FxHashSet<_> = over.iter().map(|&k| flows.flows[k].process).collect();
        let tids: Vec<_> = over.iter().map(|&k| flows.flows[k].thread).collect();
        this.user_flows_end(over)?;
        for owner in owners {
            let flows = &mut this.machine.user_flows;
            let last = !flows.contexts.values().flatten().any(|&k| flows.flows[k].process == owner);
            let leader = &mut flows.flows[owner];
            let tls = this.machine.threads.take_user_tls(&tids, &leader.process_globals, last);
            for ptr in tls {
                // An exec or exit may already have switched to another page table.
                if this.machine.user_flows.images.live.contains_key(&owner) {
                    image::free_placed_alloc(this, ptr, MiriMemoryKind::Tls.into())?;
                } else {
                    this.deallocate_ptr(ptr.into(), None, MiriMemoryKind::Tls.into())?;
                }
            }
            if last {
                image::unload(this, owner)?;
                let leader = &mut this.machine.user_flows.flows[owner];
                leader.process_globals.clear();
                for id in std::mem::take(&mut leader.heap) {
                    let tag = this.object_root_tag(id);
                    let addr = this.addr_from_alloc_id(id, None)?;
                    let ptr = Pointer::new(Some(Provenance::Concrete { alloc_id: id, tag }), Size::from_bytes(addr));
                    this.deallocate_ptr(ptr, None, MiriMemoryKind::Rust.into())?;
                }
            }
        }
        interp_ok(())
    }

    /// The machine powers off: the programs, wherever they stopped, are gone.
    fn end_user_flows(&mut self) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        if this.machine.user_flows.images.enabled() {
            while let Some(&ctx) = this.machine.user_flows.contexts.keys().next() {
                this.user_context_end(ctx)?;
            }
            return interp_ok(());
        }
        let contexts = std::mem::take(&mut this.machine.user_flows.contexts);
        this.user_flows_end(contexts.into_values().flatten().collect())
    }

    /// Goes on with flow `k`, at whose stop the kernel resumes its context.
    fn user_flow_resume(
        &mut self,
        k: usize,
        done: bool,
        pos: Pointer,
        why: Pointer,
    ) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        let label = this.machine.user_flows.flows[k].label;
        this.machine.user_flows.flows[k].arrives =
            !matches!(this.machine.user_flows.flows[k].stop, Stop::Interrupted);
        match std::mem::replace(&mut this.machine.user_flows.flows[k].stop, Stop::Running) {
            Stop::Call { ret, nr, .. } if done => {
                let results: [u64; 4] = this.uf_read(pos, POS_VALUES)?;
                eprintln!("[kmiri user] flow {k}: {nr} returned {}", results[0] as i64);
                if (results[0] as i64) < 0 {
                    // No child was made.
                    this.machine.user_flows.children.remove(&label);
                }
                #[cfg(kmiri_snapshot)]
                if std::env::var_os("KMIRI_VERIFY_FRAME_RESTORE").is_some() {
                    let thread = this.machine.user_flows.flows[k].thread;
                    match this.machine.threads.restore_snapshot(thread) {
                        Ok(depth) => eprintln!("[kmiri snapshot] restored {depth} frames"),
                        Err(reason) => throw_unsup_format!("{reason}"),
                    }
                }
                this.uf_write(ret, 0, &results)?;
            }
            // The kernel moved the program counter back: the same call again.
            Stop::Call { nr, args, ret, again } => {
                // Or the one that it put in its place (`restart_syscall`).
                let call = match again {
                    Some(call) => call,
                    None => {
                        let [kind] = this.uf_read(why, WHY_KIND)?;
                        if kind != SYSCALL {
                            throw_machine_stop!(TerminationInfo::Abort(format!(
                                "the kernel moves user flow {k} back onto its system call {nr}, but no longer has the entry of that call (its kind is {kind})"
                            )));
                        }
                        this.uf_read(why, WHY_WORDS)?
                    }
                };
                if let Some(source) = this.take_user_irq(/* returns */ true)? {
                    this.machine.user_flows.flows[k].stop =
                        Stop::Call { nr, args, ret, again: Some(call) };
                    return this.user_event(label, Event::Interrupt(source), pos, why);
                }
                eprintln!("[kmiri user] flow {k}: the kernel restarts the system call: {}", call[0]);
                this.machine.user_flows.flows[k].stop = Stop::Call { nr, args, ret, again: None };
                return this.user_event(label, Event::Syscall(call), pos, why);
            }
            Stop::Access(access) if !done => {
                if let Some(source) = this.take_user_irq(/* returns */ true)? {
                    // On a machine without a page table the kernel is asked again.
                    this.machine.user_flows.flows[k].stop = Stop::Access(access);
                    return this.user_event(label, Event::Interrupt(source), pos, why);
                }
                let mut allowed = true;
                if mirch::physical_mem().page_table().is_none() {
                    let [answer] = this.uf_read(why, WHY_WORDS + 3)?;
                    allowed = answer == 1;
                }
                if let Some(event) = this.user_flow_access(&access, allowed)? {
                    this.machine.user_flows.flows[k].stop = Stop::Access(access);
                    return this.user_event(label, event, pos, why);
                }
                let kernel = this.machine.threads.active_thread();
                return this.user_flow_enter_from(kernel, k, pos, why);
            }
            Stop::Interrupted if !done => {}
            stop => {
                throw_machine_stop!(TerminationInfo::Abort(format!(
                    "the kernel resumes user flow {k} after a system call, but it stopped for something else: {stop:?}"
                )));
            }
        }
        this.user_flow_enter(k, pos, why)
    }

    /// A new thread shares the caller's address space, but starts with its own TLS.
    fn user_thread(&mut self, parent: u64, child: u64) -> InterpResult<'tcx> {
        let flows = &mut self.eval_context_mut().machine.user_flows;
        let Some(&k) = flows.contexts.get(&parent).and_then(|v| v.last()) else {
            throw_unsup_format!("unknown thread creator");
        };
        let caller = &flows.flows[k];
        if !flows.children.contains_key(&caller.label) || flows.contexts.contains_key(&child)
            || flows.threads.keys().any(|&(id, call)| id == child || call == caller.label)
        {
            throw_unsup_format!("thread start needs a unique pending child and fresh context");
        }
        flows.threads.insert((child, caller.label), caller.process);
        interp_ok(())
    }

    #[cfg(kmiri_snapshot)]
    fn user_fork(&mut self, parent: u64, child: u64) -> InterpResult<'tcx> {
        fork::snapshot(self.eval_context_mut(), parent, child)
    }

    /// Image entries take the guest SP. Legacy programs receive a data pointer.
    fn user_flow_start(
        &mut self,
        ctx: u64,
        entry: UserStart,
        owner: Option<usize>,
        pos: Pointer,
        why: Pointer,
    ) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        if let Some(owner) = owner {
            this.machine.user_flows.images.check_space(owner)?;
        }
        // Among the objects that the interpreter makes itself: memory that no
        // kernel hands out.
        let stack_size = this.machine.kmiri_toml.as_ref()
            .and_then(|t| t.user_stack_size).unwrap_or(STACK_SIZE);
        let stack = match this.machine.user_flows.free_stacks.pop() {
            Some(stack) => stack,
            None => {
                let new = this
                    .allocate_ptr(
                        Size::from_bytes(stack_size),
                        Align::from_bytes(0x1000).unwrap(),
                        MiriMemoryKind::Machine.into(),
                        AllocInit::Uninit,
                    )
                    .report_err();
                let Ok(new) = new else {
                    let live = this.machine.user_flows.contexts.values().flatten().count();
                    throw_unsup_format!(
                        "KMiri: the configuration leaves no room for the stack ({stack_size:#x} bytes) of another user program, with {live} programs, threads and handlers there: reserve more at the top of memory with `[[memory_map]]`"
                    );
                };
                new.into()
            }
        };
        let start = stack.addr().bytes() as usize;
        let (func, data) = match entry {
            UserStart::Image(func) => {
                let [sp] = this.uf_read(pos, POS_SP)?;
                (func, ImmTy::from_scalar(Scalar::from_target_usize(sp, this), this.machine.layouts.usize))
            }
            UserStart::Legacy(Child { func, data }) => {
                let ptr = this.layout_of(Ty::new_imm_ptr(this.tcx.tcx, this.tcx.types.u8))?;
                (func, ImmTy::from_scalar(Scalar::from_maybe_pointer(data, this), ptr))
            }
        };
        let thread = this.start_regular_thread(
            None,
            func,
            ExternAbi::Rust,
            data,
            this.machine.layouts.unit,
            Some(Stack::Range { start, end: start + stack_size as usize }),
        )?;
        let k = this.machine.user_flows.flows.len();
        this.machine.threads.set_thread_name(thread, format!("user flow {k}").into_bytes());
        this.machine.user_flows.flows.push(Flow {
            thread,
            stack_ptr: stack,
            process: owner.unwrap_or(k),
            process_globals: FxHashSet::default(),
            heap: FxHashSet::default(),
            stack: start as u64..start as u64 + stack_size,
            label: 0,
            stop: Stop::Running,
            arrives: true,
            child: None,
        });
        this.machine.user_flows.contexts.entry(ctx).or_default().push(k);
        this.user_flow_enter(k, pos, why)
    }

    /// The active CPU enters user mode, in flow `k`.
    fn user_flow_enter(
        &mut self,
        k: usize,
        pos: Pointer,
        why: Pointer,
    ) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        // An interrupt that is pending arrives before the program does anything.
        if let Some(source) = this.take_user_irq(/* returns */ true)? {
            let label = this.user_flow_label()?;
            let flow = &mut this.machine.user_flows.flows[k];
            flow.label = label;
            flow.stop = Stop::Interrupted;
            return this.user_event(label, Event::Interrupt(source), pos, why);
        }
        let kernel = this.machine.threads.active_thread();
        this.user_flow_enter_from(kernel, k, pos, why)
    }

    /// The number of a new stop.
    fn user_flow_label(&mut self) -> InterpResult<'tcx, u64> {
        let label = self.eval_context_mut().machine.user_flows.new_label();
        if label_pc(label + 1) > LABEL_END {
            throw_unsup_format!("the user programs stopped too often for KMiri's addresses");
        }
        interp_ok(label)
    }

    /// The same, where the thread `kernel` waits for the program already.
    fn user_flow_enter_from(
        &mut self,
        kernel: ThreadId,
        k: usize,
        pos: Pointer,
        why: Pointer,
    ) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        let cpu = this.machine.threads.active_cpu;
        let thread = this.machine.user_flows.flows[k].thread;
        if let Some(data_race) = this.machine.data_race.as_vclocks_ref() {
            data_race.hand_over_cpu(&this.machine.threads, thread);
        }
        if !this.machine.threads.thread_ref(thread).is_enabled() {
            this.unblock_thread(thread, BlockReason::Pause)?;
        }
        let tls = if this.machine.user_flows.images.enabled() {
            this.uf_read::<1>(pos, POS_TLS)?[0]
        } else {
            0
        };
        this.machine.user_flows.entered.insert(
            cpu,
            Entered { kernel, flow: k, pos, why, tls },
        );
        this.machine.threads.set_cpu_user_mode_of(cpu, Some(kernel));
        this.machine.threads.switch_to(thread);
        interp_ok(())
    }

    /// The running flow stops for `event`: the kernel goes on.
    fn user_flow_stop(&mut self, stop: Stop, event: Event) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        let cpu = this.machine.threads.active_cpu;
        let label = this.user_flow_label()?;
        let Entered { kernel, flow: k, pos, why, .. } =
            this.machine.user_flows.entered.remove(&cpu).unwrap();
        let flow = &mut this.machine.user_flows.flows[k];
        flow.label = label;
        if matches!(stop, Stop::Call { .. })
            && let Some(child) = flow.child.take()
        {
            this.machine.user_flows.children.insert(label, child);
        }
        this.machine.user_flows.flows[k].stop = stop;
        this.user_event(label, event, pos, why)?;
        if let Some(data_race) = this.machine.data_race.as_vclocks_ref() {
            data_race.hand_over_cpu(&this.machine.threads, kernel);
        }
        this.machine.threads.set_cpu_user_mode_of(cpu, None);
        this.block_thread(
            BlockReason::Pause,
            None,
            callback!(
                @capture<'tcx> {}
                |_this, _unblock: UnblockKind| interp_ok(())
            ),
        );
        this.machine.threads.switch_to(kernel);
        interp_ok(())
    }

    /// `kern_miri_user_step` returns with `event`, and the program at stop `label`.
    fn user_event(
        &mut self,
        label: u64,
        event: Event,
        pos: Pointer,
        why: Pointer,
    ) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        let (kind, words, after) = match event {
            Event::Syscall(call) => (SYSCALL, call, LABEL_DONE),
            Event::PageFault { addr, write, present } =>
                (PAGE_FAULT, [addr, write.into(), present.into(), 0, 0, 0, 0], 0),
            Event::Interrupt(source) => {
                let (irq, line) = source.entry_args();
                (INTERRUPT, [irq.into(), line.into(), 0, 0, 0, 0, 0], 0)
            }
            Event::Access { addr, len, write } =>
                (ACCESS, [addr, len, write.into(), 0, 0, 0, 0], 0),
        };
        this.uf_write(why, WHY_KIND, &[kind])?;
        this.uf_write(why, WHY_WORDS, &words)?;
        this.uf_write(pos, POS_PC, &[label_pc(label) + after])
    }

    /// Whether the running flow was entered at a point that it has not been at
    /// yet: after a system call or an access, or at its start.
    fn user_flow_arrives(&mut self) -> bool {
        let this = self.eval_context_mut();
        let k = this.machine.user_flows.entered[&this.machine.threads.active_cpu].flow;
        std::mem::take(&mut this.machine.user_flows.flows[k].arrives)
    }

    /// The flow that the running one, a handler, was called on top of.
    fn user_flow_below(&self) -> Option<usize> {
        let this = self.eval_context_ref();
        let flows = &this.machine.user_flows;
        let k = flows.entered[&this.machine.threads.active_cpu].flow;
        let context = flows.contexts.values().find(|context| context.last() == Some(&k))?;
        context.iter().rev().nth(1).copied()
    }

    /// The function of the running flow is about to return. Only a handler
    /// that the kernel called when a system call was over may, as a function
    /// does: Tock's upcalls. Others end in a system call.
    fn user_flow_returns(&self) -> InterpResult<'tcx> {
        let this = self.eval_context_ref();
        let below = this.user_flow_below();
        if below.is_some_and(|k| matches!(this.machine.user_flows.flows[k].stop, Stop::Call { .. })) {
            return interp_ok(());
        }
        throw_machine_stop!(TerminationInfo::UserProgram(
            "its function returned, without a system call that ends it".to_owned()
        ))
    }

    /// It returned: the program goes on after the system call, without the
    /// kernel, and what the call returned are the values of the handler's
    /// registers, which mean nothing (0).
    fn user_flow_returned(&mut self) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        let cpu = this.machine.threads.active_cpu;
        let below = this.user_flow_below().unwrap();
        let Entered { kernel, flow: k, pos, why, .. } =
            this.machine.user_flows.entered.remove(&cpu).unwrap();
        let stop = std::mem::replace(&mut this.machine.user_flows.flows[below].stop, Stop::Running);
        let Stop::Call { ret, .. } = stop else { unreachable!("see `user_flow_returns`") };
        this.uf_write(ret, 0, &[0; 4])?;
        this.machine.user_flows.flows[below].arrives = true;
        eprintln!("[kmiri user] flow {k}: returns to flow {below}");
        for flows in this.machine.user_flows.contexts.values_mut() {
            flows.retain(|&flow| flow != k);
        }
        // From the flow to the one below, on the same CPU; the kernel stays the
        // thread that waits for them.
        let stack = this.machine.user_flows.flows[k].stack_ptr;
        this.machine.user_flows.free_stacks.push(stack);
        this.user_flow_enter_from(kernel, below, pos, why)
    }

    /// The running flow is at a point of its program, which `[[irq.inject]]`
    /// and `[[smp.switch]]` may name. The flow stops for the interrupt that is
    /// injected there, or, if `pending`, for one that is pending.
    fn user_flow_point(&mut self, cpu: usize, pending: bool) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        crate::snapshot::snapshot_point_reached(this, false)?;
        let mut irq = mirch::irq_point_reached(this, cpu, false, /* user */ true)?;
        mirch::smp_switch_point_reached(this, cpu, false);
        if irq.is_none()
            && pending
            && let Some(source) = this.machine.deliverable_irq(cpu)
        {
            irq = Some(this.machine.take_irq(cpu, source));
        }
        if let Some(irq) = irq {
            let kernel = this.machine.user_flows.entered[&cpu].kernel;
            let source = this.user_irq_taken(irq, kernel)?;
            this.user_flow_stop(Stop::Interrupted, Event::Interrupt(source))?;
        }
        interp_ok(())
    }

    /// The running flow, for an instruction of user programs.
    fn user_flow_of(&self, name: &str) -> InterpResult<'tcx, usize> {
        let this = self.eval_context_ref();
        let threads = &this.machine.threads;
        match this.machine.user_flows.running(threads.active_cpu, threads.active_thread()) {
            Some(k) => interp_ok(k),
            None => throw_unsup_format!("`{name}` is for user programs, but the kernel calls it"),
        }
    }

    fn user_alloc(&mut self, size: u64, align: u64) -> InterpResult<'tcx, Pointer> {
        let this = self.eval_context_mut();
        let k = this.user_flow_of("kern_miri_u_alloc")?;
        let k = this.machine.user_flows.flows[k].process;
        this.check_rust_alloc_request(size, align)?;
        let ptr: Pointer = this.allocate_ptr(
            Size::from_bytes(size),
            Align::from_bytes(align).unwrap(),
            MiriMemoryKind::Rust.into(),
            AllocInit::Uninit,
        )?.into();
        let id = ptr.provenance.unwrap().get_alloc_id().unwrap();
        this.machine.user_flows.flows[k].heap.insert(id);
        interp_ok(ptr)
    }

    fn user_dealloc(&mut self, ptr: Pointer, size: u64, align: u64) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        let k = this.user_flow_of("kern_miri_u_dealloc")?;
        let k = this.machine.user_flows.flows[k].process;
        this.check_rust_alloc_request(size, align)?;
        let Some(id) = ptr.provenance.and_then(|p| p.get_alloc_id())
            .filter(|id| this.machine.user_flows.flows[k].heap.contains(id))
        else {
            throw_machine_stop!(TerminationInfo::UserProgram("free of memory outside the active user heap".into()));
        };
        this.deallocate_ptr(ptr, Some((Size::from_bytes(size), Align::from_bytes(align).unwrap())), MiriMemoryKind::Rust.into())?;
        this.machine.user_flows.flows[k].heap.remove(&id);
        interp_ok(())
    }

    /// `kern_miri_u_call(nr, args, ret)`: a system call.
    fn user_call(&mut self, nr: u64, args: Pointer, ret: Pointer) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        let k = this.user_flow_of("kern_miri_u_call")?;
        let args: [u64; 6] = this.uf_read(args, 0)?;
        let shown: Vec<_> = args.iter().map(|a| format!("{a:#x}")).collect();
        eprintln!("[kmiri user] flow {k}: syscall {nr}({})", shown.join(", "));
        let call = [nr, args[0], args[1], args[2], args[3], args[4], args[5]];
        this.user_flow_stop(Stop::Call { nr, args, ret, again: None }, Event::Syscall(call))
    }

    /// `kern_miri_u_child(func, data, size)`: what the child does that the next
    /// system call of the flow makes. The data is copied now.
    fn user_child(&mut self, func: Pointer, data: Pointer, size: u64) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        let k = this.user_flow_of("kern_miri_u_child")?;
        let copy: Pointer = this
            .allocate_ptr(
                Size::from_bytes(size),
                Align::from_bytes(16).unwrap(),
                MiriMemoryKind::Machine.into(),
                AllocInit::Uninit,
            )?
            .into();
        this.user_own(copy);
        this.mem_copy(data, copy, Size::from_bytes(size), /* nonoverlapping */ true)?;
        this.machine.user_flows.flows[k].child = Some(Child { func, data: copy });
        interp_ok(())
    }

    /// `kern_miri_u_addr(func, at)`: gives `func` an address in user mode, `at`
    /// if that is not 0, and returns it. An `at` named before the kernel starts is
    /// the entry of a program; one that a program names is that of a handler, for
    /// a kernel that wants it inside the program's binary. With `usize::MAX`, a
    /// context that starts at an address KMiri does not know runs `func`.
    fn user_addr(&mut self, func: Pointer, at: u64) -> InterpResult<'tcx, u64> {
        let this = self.eval_context_mut();
        let any = at == this.target_usize_max();
        let entry = at != 0 && !any && !this.in_user_flow();
        let flows = &mut this.machine.user_flows;
        if at == 0
            && let Some(f) = flows.functions.iter().find(|f| !f.any && !f.entry && f.func == func)
        {
            return interp_ok(f.addr);
        }
        let addr = if at == 0 || any {
            FUNCTION_BASE + (flows.functions.len() as u64 + 1) * LABEL_STEP
        } else {
            at
        };
        let function = Function { addr, func, any, entry };
        match flows.functions.iter_mut().find(|f| f.addr == addr) {
            Some(there) => *there = function,
            None => flows.functions.push(function),
        }
        interp_ok(addr)
    }

    /// `kern_miri_u_load`, `kern_miri_u_store` and `kern_miri_u_cas`: an access
    /// to user memory. If it cannot be made now, the flow stops at it.
    fn user_access(&mut self, access: Access) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        this.user_flow_of("kern_miri_u_load`, `kern_miri_u_store` or `kern_miri_u_cas")?;
        let allowed = mirch::physical_mem().page_table().is_some();
        if let Some(event) = this.user_flow_access(&access, allowed)? {
            this.user_flow_stop(Stop::Access(access), event)?;
        }
        interp_ok(())
    }

    /// The bytes that the running flow has at `local`.
    fn user_local(&self, local: Pointer, len: u64) -> InterpResult<'tcx, Vec<u8>> {
        let this = self.eval_context_ref();
        interp_ok(this.read_bytes_ptr_strip_provenance(local, Size::from_bytes(len))?.to_vec())
    }

    /// Makes `access`, or returns why it cannot be made. All or nothing.
    fn user_flow_access(
        &mut self,
        access: &Access,
        allowed: bool,
    ) -> InterpResult<'tcx, Option<Event>> {
        let this = self.eval_context_mut();
        let &Access { addr, len, ref what, atomic } = access;
        let write = !matches!(what, What::Load(_));
        if atomic
            && !(len.is_power_of_two() && addr.is_multiple_of(len))
        {
            throw_machine_stop!(TerminationInfo::UserProgram(format!(
                "an atomic access of {len} bytes at {addr:#x}, which is not aligned"
            )));
        }
        if !allowed {
            return interp_ok(Some(Event::Access { addr, len, write }));
        }
        let page = mirch::page_size() as u64;
        let mut chunks = Vec::new();
        let mut done = 0;
        while done < len {
            let vaddr = addr.wrapping_add(done);
            let n = (page - vaddr % page).min(len - done);
            if let Some(pt) = mirch::physical_mem().page_table() {
                if let Err(present) = pt.user_walk(vaddr as usize, write) {
                    eprintln!(
                        "[kmiri user] page fault at {vaddr:#x} (write {write}, present {present})"
                    );
                    return interp_ok(Some(Event::PageFault { addr: vaddr, write, present }));
                }
            }
            chunks.push((vaddr, done as usize..(done + n) as usize));
            done += n;
        }
        this.machine.user_flows.accessing = true;
        // An atomic access is aligned, so in one page.
        let kind = if atomic { UserAccess::Atomic } else { UserAccess::Plain };
        match what {
            What::Store(bytes) =>
                for (vaddr, range) in chunks {
                    this.user_memory_write(vaddr, &bytes[range], kind)?;
                },
            What::Load(dst) =>
                for (vaddr, range) in chunks {
                    let off = Size::from_bytes(range.start);
                    let bytes = this.user_memory_read(vaddr, range.len(), kind)?;
                    this.write_bytes_ptr(dst.wrapping_offset(off, this), bytes)?;
                },
            What::Cas { old, new, found } => {
                let bytes = this.user_memory_read(addr, len as usize, kind)?;
                if bytes == *old {
                    this.user_memory_write(addr, new, UserAccess::Rmw)?;
                }
                this.write_bytes_ptr(*found, bytes)?;
            }
        }
        this.machine.user_flows.accessing = false;
        interp_ok(None)
    }

    /// An object of the kernel that the program has mapped at `vaddr`, if it is
    /// one and not untyped bytes (as in `kmiri_user.rs`).
    fn user_memory_object(&self, vaddr: u64, len: usize) -> InterpResult<'tcx, Option<Pointer>> {
        let this = self.eval_context_ref();
        let ptr = Pointer::new(Some(Provenance::Wildcard), Size::from_bytes(vaddr));
        if this.ptr_try_get_alloc_id(ptr, len as i64).is_err() {
            return interp_ok(None);
        }
        this.check_ptr_access(ptr, Size::from_bytes(len), CheckInAllocMsg::MemoryAccess)?;
        interp_ok(Some(ptr))
    }

    /// Reads user memory, in one page.
    fn user_memory_read(
        &mut self,
        vaddr: u64,
        len: usize,
        kind: UserAccess,
    ) -> InterpResult<'tcx, Vec<u8>> {
        let this = self.eval_context_mut();
        if let Some(ptr) = this.user_memory_object(vaddr, len)? {
            this.set_user_act(Some(kind));
            let bytes = this
                .read_bytes_ptr_strip_provenance(ptr, Size::from_bytes(len))
                .map(|bytes| bytes.to_vec());
            this.set_user_act(None);
            return bytes;
        }
        let paddr = mirch::untyped_paddr(this, vaddr as usize, len, false)?;
        if kind == UserAccess::Atomic {
            mirch::raw_load_acquire(this, paddr, len)?;
        } else {
            this.set_user_act(Some(kind));
            mirch::raw_read(this, paddr, len);
            this.set_user_act(None);
        }
        // SAFETY: `untyped_paddr` checked that the bytes lie in the simulated
        // physical memory.
        interp_ok(unsafe { std::slice::from_raw_parts(mirch::paddr_to_mem(paddr), len) }.to_vec())
    }

    /// Writes user memory, in one page.
    fn user_memory_write(
        &mut self,
        vaddr: u64,
        bytes: &[u8],
        kind: UserAccess,
    ) -> InterpResult<'tcx> {
        let this = self.eval_context_mut();
        if kind != UserAccess::Plain && this.machine.data_race.as_genmc_ref().is_some() {
            throw_unsup_format!("atomic stores of user programs are not supported in GenMC mode");
        }
        if let Some(ptr) = this.user_memory_object(vaddr, bytes.len())? {
            this.set_user_act(Some(kind));
            let written = this.write_bytes_ptr(ptr, bytes.iter().copied());
            this.set_user_act(None);
            return written;
        }
        let paddr = mirch::untyped_paddr(this, vaddr as usize, bytes.len(), true)?;
        let range = paddr as u64..(paddr + bytes.len()) as u64;
        let before = match kind {
            UserAccess::Rmw => mirch::physical_mem().raw_clocks.within(range),
            _ => Vec::new(),
        };
        this.set_user_act(Some(kind));
        let written = mirch::physical_write_bytes(paddr, bytes, this);
        this.set_user_act(None);
        written?;
        match kind {
            UserAccess::Plain => interp_ok(()),
            UserAccess::Atomic => mirch::raw_store_release(this, paddr, bytes.len()),
            UserAccess::Rmw => mirch::raw_rmw_release(this, paddr, bytes.len(), before),
        }
    }

    /// The panic machinery is about to run `instance` in a flow: the program
    /// failed, and the panic handler of the kernel is not its own.
    fn user_flow_panics(&self, instance: ty::Instance<'tcx>) -> bool {
        let this = self.eval_context_ref();
        let items = this.tcx.lang_items();
        let id = instance.def_id();
        [items.panic_fmt(), items.panic_impl(), items.begin_panic_fn()].contains(&Some(id))
            && this.in_user_flow()
    }
}
