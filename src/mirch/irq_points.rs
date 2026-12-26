//! Interrupts at program points (`[[irq.inject]]` in the KMiri config) and the
//! listing of program points (`[irq] list_points`).
//!
//! A program point is a place between two steps of a function: before
//! statement `statement` of basic block `block`, or before the block's
//! terminator when `statement` equals the number of statements in the block.
//! A CPU reaches a point when, after a step, the top frame of the context it
//! runs is there. The point is *eligible* when the CPU could take an interrupt
//! there: its interrupt flag is set, which inside a handler means that the
//! handler turned interrupts on, so that an interrupt there nests. The step
//! that returns from a handler leaves the interrupted frame where the interrupt
//! arrived, which is not reaching that point again.
//!
//! An entry in `raise` mode, only for the timer, makes it expire early at the
//! `occurrence`-th eligible reach of its point, and the CPU takes the interrupt
//! there. A reach at which the timer is off does not count. An entry in `hold`
//! mode keeps back the interrupts of its source that the machine raises
//! until a CPU reaches the point eligibly while one of them is pending for it,
//! the `occurrence`-th time that happens, and delivers it there; after
//! `max_hold_steps` steps of holding, the interrupts are let through. Either
//! mode acts once.
//!
//! An entry with `user = true` names user mode instead of a point in a
//! function: the CPU reaches it each time the kernel returns to user mode
//! (`kern_miri_user_step`), after it named the program's next step and before the
//! program takes it. Interrupts are on there, so every reach is eligible, and
//! the interrupt arrives from user mode.
//!
//! With `[snapshot] each_inject` (`snapshot.rs`) an entry that is due is the
//! only one in a new process, a branch, which delivers it. This one goes on as
//! if there had been no such entry.
//!
//! A `[[smp.switch]]` point (`SmpSwitchToml`) is matched the same way, at any
//! reach whatever the interrupt state: the CPU there lets another running CPU
//! take the next steps.

use rustc_data_structures::fx::{FxHashMap, FxHashSet};
use rustc_middle::mir;
use rustc_middle::ty::Instance;
use rustc_middle::ty::print::with_no_trimmed_paths;

use crate::mirch::{
    IrqConfigToml, IrqInjectMode, IrqSource, SmpConfigToml, SmpSwitchToml, TakenIrq,
};
use crate::*;

#[derive(Default)]
struct InjectState {
    /// The counted reaches of the point so far.
    reached: u64,
    done: bool,
    /// The steps during which an interrupt of a `hold` entry was held back.
    held_steps: u64,
}

/// What the config asks about one function instance.
struct InstancePoints {
    name: String,
    /// The `[[irq.inject]]` entries whose `function` the name contains, or
    /// is, for an entry with `exact`.
    inject: Vec<usize>,
    /// Likewise the `[[smp.switch]]` entries.
    switch: Vec<usize>,
    /// Whether the name contains one of `list_points`.
    list: bool,
}

pub struct IrqPoints<'tcx> {
    states: Vec<InjectState>,
    instances: FxHashMap<Instance<'tcx>, InstancePoints>,
    /// The points printed so far for `list_points`, with their eligibility.
    listed: FxHashSet<(Instance<'tcx>, mir::BasicBlock, usize, bool)>,
    /// The sources whose interrupts `hold` entries hold back now.
    held: Vec<IrqSource>,
    /// Whether there is anything to do after a step.
    active: bool,
    /// The `[[smp.switch]]` entries, and how often each point was reached.
    switch: Vec<SmpSwitchToml>,
    switch_reached: Vec<u64>,
}

impl<'tcx> IrqPoints<'tcx> {
    pub fn new(config: &IrqConfigToml, smp: &SmpConfigToml) -> Self {
        let mut points = Self {
            states: config.inject().iter().map(|_| InjectState::default()).collect(),
            instances: FxHashMap::default(),
            listed: FxHashSet::default(),
            held: Vec::new(),
            active: false,
            switch: smp.switch_points().to_vec(),
            switch_reached: vec![0; smp.switch_points().len()],
        };
        points.update(config);
        points
    }

    /// Whether the interrupts of `source` are held back now.
    pub fn holds(&self, source: IrqSource) -> bool {
        self.held.contains(&source)
    }

    /// The config has more `[[irq.inject]]` entries, after the ones it had.
    pub fn injects_added(&mut self, config: &IrqConfigToml) {
        self.states.resize_with(config.inject().len(), InjectState::default);
        // They say which entries are about a function.
        self.instances.clear();
        self.update(config);
    }

    /// Of the `[[irq.inject]]` entries, only `i` takes part.
    pub fn only_inject(&mut self, i: usize, config: &IrqConfigToml) {
        for (j, state) in self.states.iter_mut().enumerate() {
            state.done = j != i;
        }
        self.update(config);
    }

    /// The entries that were not due yet, and may still be.
    pub fn injects_left(&self) -> Vec<usize> {
        (0..self.states.len()).filter(|&i| !self.states[i].done).collect()
    }

    /// Recomputes `held` and `active` after an entry is done.
    fn update(&mut self, config: &IrqConfigToml) {
        self.held.clear();
        for (inject, state) in config.inject().iter().zip(&self.states) {
            if inject.mode == IrqInjectMode::Hold && !state.done {
                self.held.push(inject.source);
            }
        }
        self.active = !config.list_points().is_empty()
            || self.states.iter().any(|s| !s.done)
            || !self.switch.is_empty();
    }

    fn instance(&mut self, config: &IrqConfigToml, instance: Instance<'tcx>) -> &InstancePoints {
        let switch_points = &self.switch;
        self.instances.entry(instance).or_insert_with(|| {
            let name = with_no_trimmed_paths!(instance.to_string());
            let names = |function: &str, exact: bool| {
                if exact { name == function } else { name.contains(function) }
            };
            let inject = config
                .inject()
                .iter()
                .enumerate()
                .filter(|(_, inject)| !inject.user && names(&inject.function, inject.exact))
                .map(|(i, _)| i)
                .collect();
            let switch = switch_points
                .iter()
                .enumerate()
                .filter(|(_, point)| names(&point.function, point.exact))
                .map(|(i, _)| i)
                .collect();
            let list = config.list_points().iter().any(|s| name.contains(s.as_str()));
            InstancePoints { name, inject, switch, list }
        })
    }

    /// Whether a function whose name contains `within` is on the stack.
    fn within_on_stack(
        &mut self,
        config: &IrqConfigToml,
        stack: Vec<Instance<'tcx>>,
        within: &str,
    ) -> bool {
        stack.into_iter().any(|instance| self.instance(config, instance).name.contains(within))
    }
}

impl<'tcx> MiriMachine<'tcx> {
    /// Counts a step for the `hold` entries holding back an interrupt, and
    /// lets the interrupts of those that held for `max_hold_steps` through.
    fn count_held_steps(&mut self) {
        if self.irq_points.held.is_empty() {
            return;
        }
        let mut expired = false;
        for (i, inject) in self.irq_config.inject().iter().enumerate() {
            if inject.mode != IrqInjectMode::Hold || self.irq_points.states[i].done {
                continue;
            }
            let source = inject.source;
            if !(0..self.irqs.cpus.len()).any(|cpu| self.irq_source_pending(cpu, source)) {
                continue;
            }
            let state = &mut self.irq_points.states[i];
            state.held_steps += 1;
            if state.held_steps == 1 {
                eprintln!(
                    "KMiri IRQ: action=hold-started inject={i} source={source} global_block_count={}",
                    self.basic_block_count,
                );
            }
            if state.held_steps > inject.max_hold_steps {
                state.done = true;
                expired = true;
                eprintln!(
                    "KMiri IRQ: action=hold-expired inject={i} source={source} steps={} global_block_count={}",
                    inject.max_hold_steps, self.basic_block_count,
                );
            }
        }
        if expired {
            self.irq_points.update(&self.irq_config);
        }
    }

}

/// Runs after each step of the context on CPU `cpu`: prints the point it is
/// at for `list_points`, counts the steps of held interrupts, and returns the
/// interrupt that an `[[irq.inject]]` entry delivers at this point, if any.
/// `after_return` says that the step returned from a handler, so the point is
/// not reached anew. `user`: the context is a user program
/// (`shims/kmiri_user_flow.rs`), where interrupts are on whatever the flag.
pub(crate) fn irq_point_reached<'tcx>(
    ecx: &mut MiriInterpCx<'tcx>,
    cpu: usize,
    after_return: bool,
    user: bool,
) -> InterpResult<'tcx, Option<TakenIrq>> {
    if !ecx.machine.irq_points.active {
        return interp_ok(None);
    }
    ecx.machine.count_held_steps();
    if after_return {
        return interp_ok(None);
    }
    let Some(frame) = ecx.active_thread_stack().last() else { return interp_ok(None) };
    let Some(loc) = frame.current_loc().left() else { return interp_ok(None) };
    let instance = frame.instance();
    let statement_count = frame.body().basic_blocks[loc.block].statements.len();
    let span = frame.current_span();

    let machine = &mut ecx.machine;
    let eligible = machine.irq_entry.is_some() && (user || machine.irqs.cpus[cpu].enabled);
    let list = machine.irq_points.instance(&machine.irq_config, instance).list;
    if list && machine.irq_points.listed.insert((instance, loc.block, loc.statement_index, eligible)) {
        let name = &machine.irq_points.instances[&instance].name;
        eprintln!(
            "KMiri IRQ point: fn={name} block={} statement={} kind={} eligible={eligible} span={}",
            loc.block.index(),
            loc.statement_index,
            if loc.statement_index == statement_count { "terminator" } else { "statement" },
            ecx.tcx.sess.source_map().span_to_diagnostic_string(span),
        );
    }

    let machine = &mut ecx.machine;
    let candidates: Vec<usize> = machine.irq_points.instances[&instance]
        .inject
        .iter()
        .copied()
        .filter(|&i| {
            let inject = &machine.irq_config.inject()[i];
            inject.block == Some(loc.block.as_u32())
                && inject.statement == loc.statement_index
                && !machine.irq_points.states[i].done
        })
        .collect();
    if !eligible || candidates.is_empty() {
        return interp_ok(None);
    }
    let due = due_injects(ecx, cpu, candidates);
    let Some(i) = inject_to_deliver(ecx, due)? else { return interp_ok(None) };
    let place = format!(
        "fn={} block={} statement={}",
        ecx.machine.irq_points.instances[&instance].name,
        loc.block.index(),
        loc.statement_index,
    );
    interp_ok(Some(deliver_inject(ecx, cpu, i, &place)?))
}

/// The kernel returns to user mode on CPU `cpu`: returns the interrupt that an
/// `[[irq.inject]]` entry with `user` delivers there, if any.
pub(crate) fn irq_user_mode_reached<'tcx>(
    ecx: &mut MiriInterpCx<'tcx>,
    cpu: usize,
) -> InterpResult<'tcx, Option<TakenIrq>> {
    if !ecx.machine.irq_points.active {
        return interp_ok(None);
    }
    let states = &ecx.machine.irq_points.states;
    let candidates = (0..states.len())
        .filter(|&i| ecx.machine.irq_config.inject()[i].user && !states[i].done)
        .collect();
    let due = due_injects(ecx, cpu, candidates);
    let Some(i) = inject_to_deliver(ecx, due)? else { return interp_ok(None) };
    interp_ok(Some(deliver_inject(ecx, cpu, i, "user")?))
}

/// CPU `cpu` reached the point of the entries `candidates` eligibly: counts it,
/// and returns the entries that are due. Every entry at the point counts the
/// reach, also after one of them is due.
fn due_injects<'tcx>(
    ecx: &mut MiriInterpCx<'tcx>,
    cpu: usize,
    candidates: Vec<usize>,
) -> Vec<usize> {
    let mut due = Vec::new();
    for i in candidates {
        let inject = ecx.machine.irq_config.inject()[i].clone();
        if let Some(within) = &inject.within {
            let stack: Vec<Instance<'tcx>> =
                ecx.active_thread_stack().iter().map(|frame| frame.instance()).collect();
            let machine = &mut ecx.machine;
            if !machine.irq_points.within_on_stack(&machine.irq_config, stack, within) {
                continue;
            }
        }
        let machine = &mut ecx.machine;
        let counts = match inject.mode {
            IrqInjectMode::Raise => machine.can_expire_timer(cpu),
            IrqInjectMode::Hold => machine.irq_source_pending(cpu, inject.source),
        };
        if !counts {
            continue;
        }
        let state = &mut machine.irq_points.states[i];
        state.reached += 1;
        if state.reached >= inject.occurrence {
            due.push(i);
        }
    }
    due
}

/// Of the entries `due`, the one to deliver: the first, and another one that is
/// due as well is delivered at the next eligible reach. With `[snapshot]
/// each_inject`, each of them in a new process and none in this one.
fn inject_to_deliver<'tcx>(
    ecx: &mut MiriInterpCx<'tcx>,
    due: Vec<usize>,
) -> InterpResult<'tcx, Option<usize>> {
    let each = ecx.machine.kmiri_toml.as_ref().and_then(|toml| toml.snapshot());
    if due.is_empty() || !each.is_some_and(|snapshot| snapshot.forks_each_inject()) {
        return interp_ok(due.first().copied());
    }
    for i in due {
        if crate::snapshot::fork_inject(ecx, i)? {
            let machine = &mut ecx.machine;
            machine.irq_points.only_inject(i, &machine.irq_config);
            return interp_ok(Some(i));
        }
        ecx.machine.irq_points.states[i].done = true;
    }
    let machine = &mut ecx.machine;
    machine.irq_points.update(&machine.irq_config);
    if machine.irq_points.injects_left().is_empty() {
        // Nothing is left to branch off: how this run ends says nothing.
        throw_machine_stop!(TerminationInfo::Exit { exit_code: 0, leak_check: false });
    }
    interp_ok(None)
}

/// CPU `cpu` takes the interrupt of entry `i` at `place`.
fn deliver_inject<'tcx>(
    ecx: &mut MiriInterpCx<'tcx>,
    cpu: usize,
    i: usize,
    place: &str,
) -> InterpResult<'tcx, TakenIrq> {
    let inject = ecx.machine.irq_config.inject()[i].clone();
    let source = inject.source;
    ecx.machine.irq_points.states[i].done = true;
    if inject.mode == IrqInjectMode::Raise {
        ecx.machine.expire_timer(cpu);
        super::advance_due_devices(ecx)?;
    }
    let irq = ecx.machine.take_irq(cpu, source);
    let machine = &mut ecx.machine;
    machine.irq_points.update(&machine.irq_config);
    eprintln!(
        "KMiri IRQ: event={} cpu={cpu} action=injected inject={i} mode={} source={source} {place} occurrence={} global_block_count={}",
        irq.event_id,
        if inject.mode == IrqInjectMode::Raise { "raise" } else { "hold" },
        inject.occurrence,
        machine.basic_block_count,
    );
    interp_ok(irq)
}

/// Runs after each step of the context on CPU `cpu`, after
/// `irq_point_reached`: at a `[[smp.switch]]` point, lets another running CPU
/// take the next steps. `after_return` as for `irq_point_reached`.
pub(crate) fn smp_switch_point_reached<'tcx>(
    ecx: &mut MiriInterpCx<'tcx>,
    cpu: usize,
    after_return: bool,
) {
    if ecx.machine.irq_points.switch.is_empty() || after_return {
        return;
    }
    let Some(frame) = ecx.active_thread_stack().last() else { return };
    let Some(loc) = frame.current_loc().left() else { return };
    let instance = frame.instance();

    let machine = &mut ecx.machine;
    machine.irq_points.instance(&machine.irq_config, instance);
    let points = &machine.irq_points;
    let candidates: Vec<usize> = points.instances[&instance]
        .switch
        .iter()
        .copied()
        .filter(|&i| {
            let point = &points.switch[i];
            point.block == loc.block.as_u32() && point.statement == loc.statement_index
        })
        .collect();
    for i in candidates {
        let point = ecx.machine.irq_points.switch[i].clone();
        if let Some(within) = &point.within {
            let stack: Vec<Instance<'tcx>> =
                ecx.active_thread_stack().iter().map(|frame| frame.instance()).collect();
            let machine = &mut ecx.machine;
            if !machine.irq_points.within_on_stack(&machine.irq_config, stack, within) {
                continue;
            }
        }
        let reached = &mut ecx.machine.irq_points.switch_reached[i];
        *reached += 1;
        let reached = *reached;
        if point.occurrence.is_some_and(|occurrence| occurrence != reached) {
            continue;
        }
        // With no other running CPU, this one goes on.
        let moved = !ecx.machine.threads.other_runnable_cpus().is_empty();
        ecx.yield_to_other_cpu();
        eprintln!(
            "KMiri SMP: cpu={cpu} action=switch-point switch={i} fn={} block={} statement={} reach={reached} moved={moved} global_block_count={}",
            ecx.machine.irq_points.instances[&instance].name,
            loc.block.index(),
            loc.statement_index,
            ecx.machine.basic_block_count,
        );
        return;
    }
}
