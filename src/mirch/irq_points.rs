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
//! An entry in `raise` mode delivers its vector at the `occurrence`-th eligible
//! reach of its point. An entry in `hold` mode keeps back the interrupts of its
//! vector that the machine raises (an IPI, a device interrupt, a timer level)
//! until a CPU reaches the point eligibly while one of them is pending for it,
//! the `occurrence`-th time that happens, and delivers it there; after
//! `max_hold_steps` steps of holding, the interrupts are let through. Either
//! mode acts once.
//!
//! A `[[smp.switch]]` point (`SmpSwitchToml`) is matched the same way, at any
//! reach whatever the interrupt state: the CPU there lets another running CPU
//! take the next steps.

use rustc_data_structures::fx::{FxHashMap, FxHashSet};
use rustc_middle::mir;
use rustc_middle::ty::Instance;
use rustc_middle::ty::print::with_no_trimmed_paths;

use crate::machine::{IrqSource, PendingIrq};
use crate::mirch::{IrqConfigToml, IrqInjectMode, SmpConfigToml, SmpSwitchToml};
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
    /// The vectors that `hold` entries hold back now, one bit per vector.
    held: [u64; 4],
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
            held: [0; 4],
            active: false,
            switch: smp.switch_points().to_vec(),
            switch_reached: vec![0; smp.switch_points().len()],
        };
        points.update(config);
        points
    }

    /// Whether the interrupts of `vector` are held back now.
    pub fn holds(&self, vector: u8) -> bool {
        self.held[usize::from(vector / 64)] & (1 << (vector % 64)) != 0
    }

    /// Whether no interrupts are held back now.
    pub fn holds_none(&self) -> bool {
        self.held == [0; 4]
    }

    /// Recomputes `held` and `active` after an entry is done.
    fn update(&mut self, config: &IrqConfigToml) {
        self.held = [0; 4];
        for (inject, state) in config.inject().iter().zip(&self.states) {
            if inject.mode == IrqInjectMode::Hold && !state.done {
                let vector = inject.vector.unwrap();
                self.held[usize::from(vector / 64)] |= 1 << (vector % 64);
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
                .filter(|(_, inject)| names(&inject.function, inject.exact))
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
    /// Whether vector `vector` is pending for CPU `cpu`: queued, or a level
    /// that is raised and not masked.
    fn vector_pending(&self, cpu: usize, vector: u8) -> bool {
        self.irq_cpus[cpu].pending.iter().any(|pending| pending.vector == vector)
            || (self.irq_source_enabled(cpu, vector) && self.irq_level_raised(cpu, vector))
    }

    /// Counts a step for the `hold` entries holding back an interrupt, and
    /// lets the interrupts of those that held for `max_hold_steps` through.
    fn count_held_steps(&mut self) {
        if self.irq_points.holds_none() {
            return;
        }
        let mut expired = false;
        for (i, inject) in self.irq_config.inject().iter().enumerate() {
            if inject.mode != IrqInjectMode::Hold || self.irq_points.states[i].done {
                continue;
            }
            let vector = inject.vector.unwrap();
            if !(0..self.irq_cpus.len()).any(|cpu| self.vector_pending(cpu, vector)) {
                continue;
            }
            let state = &mut self.irq_points.states[i];
            state.held_steps += 1;
            if state.held_steps == 1 {
                eprintln!(
                    "KMiri IRQ: action=hold-started inject={i} vector={vector} global_block_count={}",
                    self.basic_block_count,
                );
            }
            if state.held_steps > inject.max_hold_steps {
                state.done = true;
                expired = true;
                eprintln!(
                    "KMiri IRQ: action=hold-expired inject={i} vector={vector} steps={} global_block_count={}",
                    inject.max_hold_steps, self.basic_block_count,
                );
            }
        }
        if expired {
            self.irq_points.update(&self.irq_config);
        }
    }

    /// Takes the pending interrupt of vector `vector` for CPU `cpu`, queued or
    /// a level.
    fn take_vector(&mut self, cpu: usize, vector: u8) -> PendingIrq {
        let queue = &mut self.irq_cpus[cpu].pending;
        if let Some(i) = queue.iter().position(|pending| pending.vector == vector) {
            return queue.remove(i).unwrap();
        }
        let source =
            if vector == mirch::PLIC_EXTERNAL_VECTOR { IrqSource::Plic } else { IrqSource::Clint };
        let event_id = self.next_irq_event_id;
        self.next_irq_event_id = self.next_irq_event_id.wrapping_add(1);
        PendingIrq { vector, event_id, source, clock: None }
    }
}

/// Runs after each step of the context on CPU `cpu`: prints the point it is
/// at for `list_points`, counts the steps of held interrupts, and returns the
/// interrupt that an `[[irq.inject]]` entry delivers at this point, if any.
/// `after_return` says that the step returned from a handler, so the point is
/// not reached anew.
pub(crate) fn irq_point_reached<'tcx>(
    ecx: &mut MiriInterpCx<'tcx>,
    cpu: usize,
    after_return: bool,
) -> InterpResult<'tcx, Option<PendingIrq>> {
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
    let eligible = machine.irq_config.enabled()
        && machine.irq_entry.is_some()
        && machine.irq_cpus[cpu].enabled;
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
            inject.block == loc.block.as_u32()
                && inject.statement == loc.statement_index
                && !machine.irq_points.states[i].done
        })
        .collect();
    if !eligible || candidates.is_empty() {
        return interp_ok(None);
    }
    // Every entry at the point counts the reach, also after one of them is
    // due: the first entry that is due is delivered here, and another one that
    // is due as well is delivered at the next eligible reach.
    let mut due = None;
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
        // An entry without a vector raises the timer interrupt: the vector the
        // kernel registered (`kern_miri_set_timer_vector`), or else the CPU's
        // local timer expires here (`MiriMachine::local_timer`).
        let local_timer = if inject.mode == IrqInjectMode::Raise
            && inject.vector.is_none()
            && machine.timer_vector.is_none()
        {
            machine.local_timer(cpu)
        } else {
            None
        };
        let vector = match inject.mode {
            IrqInjectMode::Raise => {
                let Some(vector) = inject
                    .vector
                    .or(machine.timer_vector)
                    .or(local_timer.map(|(_, vector)| vector))
                else {
                    continue;
                };
                vector
            }
            IrqInjectMode::Hold => {
                let vector = inject.vector.unwrap();
                if !machine.vector_pending(cpu, vector) {
                    continue;
                }
                vector
            }
        };
        let state = &mut machine.irq_points.states[i];
        state.reached += 1;
        if state.reached >= inject.occurrence && due.is_none() {
            due = Some((i, inject, vector, local_timer));
        }
    }
    if let Some((i, inject, vector, local_timer)) = due {
        let machine = &mut ecx.machine;
        machine.irq_points.states[i].done = true;
        let pending = if let Some((time, _)) = local_timer {
            // Time moves on to when the timer expires, its device raises the
            // interrupt, and that one is delivered here.
            if time > machine.time_now() {
                machine.clock.set(time, machine.basic_block_count);
            }
            super::advance_devices(ecx)?;
            ecx.machine.take_vector(cpu, vector)
        } else {
            match inject.mode {
                IrqInjectMode::Raise => {
                    let event_id = machine.next_irq_event_id;
                    machine.next_irq_event_id = machine.next_irq_event_id.wrapping_add(1);
                    PendingIrq { vector, event_id, source: IrqSource::Injected, clock: None }
                }
                IrqInjectMode::Hold => machine.take_vector(cpu, vector),
            }
        };
        let machine = &mut ecx.machine;
        machine.irq_points.update(&machine.irq_config);
        eprintln!(
            "KMiri IRQ: event={} cpu={cpu} action=injected inject={i} mode={} vector={vector} source={:?} fn={} block={} statement={} occurrence={} global_block_count={}",
            pending.event_id,
            if inject.mode == IrqInjectMode::Raise { "raise" } else { "hold" },
            pending.source,
            machine.irq_points.instances[&instance].name,
            loc.block.index(),
            loc.statement_index,
            inject.occurrence,
            machine.basic_block_count,
        );
        return interp_ok(Some(pending));
    }
    interp_ok(None)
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
