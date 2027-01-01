//! This file contains Miri's scheduler, which is in charge of picking the next thread to run when
//! the current thread blocks/yields. It also manages timeouts and runs an async event loop
//! to deal with host I/O. In GenMC mode, it handles delegating schedule control to GenMC.

use std::cell::RefCell;
use std::fmt;
use std::sync::atomic::Ordering;
use std::task::Poll;
use std::time::Duration;

use rand::seq::IteratorRandom;
use rustc_abi::ExternAbi;
use rustc_const_eval::CTRL_C_RECEIVED;
use rustc_index::Idx;
use rustc_middle::mir;
use rustc_span::DUMMY_SP;

use crate::mirch::PageState;
use crate::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SchedulingAction {
    /// Execute step on the active thread.
    ExecuteStep,
    /// Wait for a bit, but at most as long as the duration specified.
    /// We wake up early if an I/O event happened.
    /// If the duration is [`None`], we sleep indefinitely. This is
    /// only allowed when isolation is disabled and there are threads waiting for I/O!
    SleepAndWaitForIo(Option<Duration>),
}

/// When we need to perform an operation but don't have an `ecx` around to run it immediately, we
/// can register a callback here and it will be invoked on the next scheduler call.
#[derive(Default)]
pub struct DelayedCallbacks {
    callbacks: RefCell<Vec<DelayedCallback>>,
}

pub type DelayedCallback = Box<dyn for<'tcx> FnOnce(&mut MiriInterpCx<'tcx>) -> InterpResult<'tcx>>;

impl fmt::Debug for DelayedCallbacks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DelayedCallbacks").field("callbacks", &"_").finish()
    }
}

impl DelayedCallbacks {
    /// Register a callback to be invoked the next time the current thread yields/blocks.
    pub fn add(&self, callback: DelayedCallback) {
        self.callbacks.borrow_mut().push(callback);
    }

    fn process<'tcx>(ecx: &mut MiriInterpCx<'tcx>) -> InterpResult<'tcx> {
        loop {
            // Avoid keeping the RefCell open over the callback.
            let Some(callback) = ecx.machine.delayed_callbacks.callbacks.borrow_mut().pop() else {
                return interp_ok(());
            };
            (callback)(ecx)?;
        }
    }
}

impl<'tcx> EvalContextPrivExt<'tcx> for MiriInterpCx<'tcx> {}
trait EvalContextPrivExt<'tcx>: MiriInterpCxExt<'tcx> {
    #[inline]
    fn run_on_stack_empty(&mut self) -> InterpResult<'tcx, Poll<()>> {
        let ecx = self.eval_context_mut();
        let active_thread = ecx.active_thread_mut();
        active_thread.origin_span = DUMMY_SP; // reset, the old value no longer applies
        let mut callback = active_thread
            .on_stack_empty
            .take()
            .expect("`on_stack_empty` not set up, or already running");
        let res = callback(ecx)?;
        ecx.active_thread_mut().on_stack_empty = Some(callback);
        interp_ok(res)
    }

    /// Decide which action to take next and on which thread.
    ///
    /// The currently implemented scheduling policy is the one that is commonly
    /// used in stateless model checkers such as Loom: run the active thread as
    /// long as we can and switch only when we have to (the active thread was
    /// blocked, terminated, or has explicitly asked to be preempted).
    ///
    /// If GenMC mode is active, the scheduling is instead handled by GenMC.
    fn schedule(&mut self) -> InterpResult<'tcx, SchedulingAction> {
        let ecx = self.eval_context_mut();

        // A simulated IRQ runs synchronously on the interrupted thread and CPU, so
        // no other context of this CPU runs until its handler returns, unless the
        // handler itself switches to one (a kernel that preempts on interrupt
        // return). Other CPUs keep running meanwhile: a yield in the handler (such
        // as a spin-loop hint) lets another CPU run, and random CPU switches apply.
        let cpu = ecx.machine.threads.active_cpu;
        if ecx.machine.cpu_in_irq(cpu) {
            if ecx.machine.threads.switch_requested()
                && let Some(res) = ecx.machine.threads.schedule_switch_thread_and_cpu()
            {
                return res;
            }
            if std::mem::take(&mut ecx.machine.threads.yield_active_thread) {
                ecx.yield_to_other_cpu();
            }
            ecx.machine.threads.apply_cpu_switch();
            return interp_ok(SchedulingAction::ExecuteStep);
        }

        // In GenMC mode, we let GenMC do the scheduling.
        if ecx.machine.data_race.as_genmc_ref().is_some() {
            loop {
                let genmc_ctx = ecx.machine.data_race.as_genmc_ref().unwrap();
                let Some(next_thread_id) = genmc_ctx.schedule_thread(ecx)? else {
                    return interp_ok(SchedulingAction::ExecuteStep);
                };
                // If a thread is blocked on GenMC, we have to implicitly unblock it when it gets scheduled again.
                if ecx.machine.threads.thread_ref(next_thread_id).is_blocked_on(BlockReason::Genmc)
                {
                    info!(
                        "GenMC: scheduling blocked thread {next_thread_id:?}, so we unblock it now."
                    );
                    ecx.unblock_thread(next_thread_id, BlockReason::Genmc)?;
                }
                // The thread we just unblocked may have been blocked again during the unblocking callback.
                // In that case, we need to ask for a different thread to run next.
                let thread_manager = &mut ecx.machine.threads;
                if thread_manager.thread_ref(next_thread_id).is_enabled() {
                    // Set the new active thread.
                    thread_manager.set_active_thread(next_thread_id);
                    return interp_ok(SchedulingAction::ExecuteStep);
                }
            }
        }

        // We are not in GenMC mode, so we control the scheduling.
        let thread_manager = &mut ecx.machine.threads;

        // kmiri: thread and cpu switch
        if let Some(res) = thread_manager.schedule_switch_thread_and_cpu() {
            return res;
        }

        if ecx.machine.threads.is_cpu_halted(ecx.machine.threads.active_cpu) {
            if !ecx.machine.threads.other_runnable_cpus().is_empty() {
                ecx.yield_to_other_cpu();
                ecx.machine.threads.apply_cpu_switch();
                return interp_ok(SchedulingAction::ExecuteStep);
            }
            // Time moves on to the next deadline of a halted CPU's timer, or the
            // next time a device changes by itself, until one of them wakes a
            // CPU; nothing else would happen before. A CPU that stopped for
            // good (`kern_miri_cpu_stop`) is not woken by anything.
            let halted: Vec<usize> = (0..ecx.machine.threads.num_cpus())
                .filter(|&c| {
                    ecx.machine.threads.is_cpu_halted(c)
                        && !ecx.machine.threads.is_cpu_halted_for_good(c)
                })
                .collect();
            // A CPU whose user program computes (`MiriMachine::start_user_run`)
            // wakes when it is done.
            let run_ends: Vec<(usize, u64)> = halted
                .iter()
                .filter_map(|&c| ecx.machine.user_run_end(c).map(|end| (c, end)))
                .collect();
            let wakes = |ecx: &MiriInterpCx<'tcx>, c: usize| {
                ecx.machine.irq_wakes(c)
                    || run_ends
                        .iter()
                        .any(|&(cpu, end)| cpu == c && end <= ecx.machine.time_now())
            };
            let mut woken: Vec<usize> = halted.iter().copied().filter(|&c| wakes(ecx, c)).collect();
            // Devices may change by themselves without waking a CPU (input for
            // a device whose line is masked). When events have woken none for
            // this long (an hour), nothing is taken to wake one.
            const MAX_IDLE_NANOS: u64 = 3_600_000_000_000;
            let give_up = ecx.machine.time_now().saturating_add(MAX_IDLE_NANOS);
            while woken.is_empty() && !halted.is_empty() {
                let now = ecx.machine.time_now();
                let Some(next) = halted
                    .iter()
                    .map(|&c| ecx.machine.irqs.cpus[c].deadline)
                    .chain([ecx.machine.next_device_event])
                    .chain(run_ends.iter().map(|&(_, end)| end))
                    .filter(|&t| t > now && t != u64::MAX)
                    .min()
                else {
                    break;
                };
                ecx.machine.skip_halted_time(next);
                crate::mirch::advance_devices(ecx)?;
                woken = halted.iter().copied().filter(|&c| wakes(ecx, c)).collect();
                if next >= give_up {
                    break;
                }
            }
            if !woken.is_empty() {
                for &cpu in &woken {
                    ecx.machine.threads.set_cpu_halted(cpu, false);
                }
                ecx.machine.threads.set_active_cpu(woken[0]);
                if ecx.machine.irq_config.trace() {
                    eprintln!(
                        "KMiri IRQ: cpu={} action=time-skipped time={} reason=all-halted",
                        woken[0],
                        ecx.machine.time_now(),
                    );
                }
                return interp_ok(SchedulingAction::ExecuteStep);
            }
            // Another CPU's context may be blocked (on a timeout or host I/O). Let Miri's
            // unblocking machinery run, but never step the halted CPU.
            DelayedCallbacks::process(ecx)?;
            if ecx.machine.communicate() {
                ecx.poll_and_unblock(Some(Duration::ZERO))?;
            }
            let sleep_time = ecx.unblock_expired_deadlines()?;
            if let Some(&cpu) = ecx.machine.threads.other_runnable_cpus().first() {
                ecx.machine.threads.set_active_cpu(cpu);
                return interp_ok(SchedulingAction::ExecuteStep);
            }
            if let Some(sleep_time) = sleep_time {
                return interp_ok(SchedulingAction::SleepAndWaitForIo(Some(sleep_time)));
            }
            if ecx.any_thread_blocked_on_host() {
                return interp_ok(SchedulingAction::SleepAndWaitForIo(None));
            }
            let any_blocked = (0..ecx.machine.threads.num_cpus()).any(|c| {
                !ecx.machine.threads.is_cpu_halted(c)
                    && ecx.machine.threads.cpu_thread(c).is_some()
                    && !ecx.machine.threads.is_cpu_thread_enabled(c)
            });
            if any_blocked {
                throw_machine_stop!(TerminationInfo::GlobalDeadlock);
            }
            {
                let halted = (0..ecx.machine.threads.num_cpus())
                    .filter(|&c| ecx.machine.threads.is_cpu_halted(c))
                    .map(|c| {
                        let name = ecx
                            .machine
                            .threads
                            .cpu_thread(c)
                            .map(|t| ecx.machine.threads.get_thread_display_name(t))
                            .unwrap_or_else(|| "<none>".to_owned());
                        (c, name)
                    })
                    .collect();
                throw_machine_stop!(TerminationInfo::AllCpusHalted { halted });
            }
        }

        // kmiri: kernel contexts are resumed only by the kernel's own switches, never
        // picked by the scheduler below. A yield of a CPU context (a spin-loop hint or
        // a preemption point) lets another CPU run instead.
        if ecx.machine.threads.yield_active_thread
            && !ecx.machine.kernel_threads.is_empty()
            && ecx.machine.threads.active_thread_ref().is_enabled()
        {
            ecx.machine.threads.yield_active_thread = false;
            ecx.yield_to_other_cpu();
            ecx.machine.threads.apply_cpu_switch();
            return interp_ok(SchedulingAction::ExecuteStep);
        }
        let thread_manager = &mut ecx.machine.threads;

        // Check if we can just keep running the current thread.
        if thread_manager.active_thread_ref().is_enabled() && !thread_manager.yield_active_thread {
            // The currently active thread is still enabled, just continue with it.
            return interp_ok(SchedulingAction::ExecuteStep);
        }

        // The active thread yielded or got terminated. Let's see if there are any I/O events
        // or timeouts to take care of.

        // There may be delayed callbacks we have to process, which may unblock more threads.
        DelayedCallbacks::process(ecx)?;

        if ecx.machine.communicate() {
            // When isolation is disabled we need to check for events for threads
            // which are blocked on host I/O. Unlike the `poll_and_unblock` before
            // any foreign item, the call here is needed to ensure that threads which
            // are blocked on host I/O are woken up even if no shimmed functions are
            // executed afterwards.
            // We do this before running any other threads such that the threads
            // which received events are available for scheduling afterwards.

            // Perform a non-blocking poll for newly available I/O events from the OS.
            ecx.poll_and_unblock(Some(Duration::ZERO))?;
        }

        // We also check timeouts before running any other thread, to ensure that timeouts
        // "in the past" fire before any other thread can take an action. This ensures that for
        // `pthread_cond_timedwait`, "an error is returned if [...] the absolute time specified by
        // abstime has already been passed at the time of the call".
        // <https://pubs.opengroup.org/onlinepubs/9699919799/functions/pthread_cond_timedwait.html>
        let potential_sleep_time = ecx.unblock_expired_deadlines()?;

        let thread_manager = &mut ecx.machine.threads;
        let rng = ecx.machine.rng.get_mut();

        // No callbacks immediately scheduled, pick a regular thread to execute.
        // The active thread blocked or yielded. So we go search for another enabled thread.
        // We build the list of threads by starting with the threads after the current one, followed by
        // the threads before the current one and then the current thread itself (i.e., this iterator acts
        // like `threads.rotate_left(self.active_thread.index() + 1)`. This ensures that if we pick the first
        // eligible thread, we do regular round-robin scheduling, and all threads get a chance to take a step.
        let mut threads_iter = thread_manager
            .all_threads()
            .skip(thread_manager.active_thread().index() + 1)
            .chain(thread_manager.all_threads().take(thread_manager.active_thread().index() + 1))
            .filter(|(id, thread)| {
                thread.is_enabled() && !thread_manager.is_halted_cpu_context(*id)
            });
        // Pick a new thread, and switch to it.
        let new_thread = if thread_manager.fixed_scheduling() {
            let next = threads_iter.next();
            drop(threads_iter);
            next
        } else {
            threads_iter.choose(rng)
        };

        if let Some((id, _thread)) = new_thread {
            if thread_manager.active_thread() != id {
                thread_manager.set_active_thread(id);
            }
        }
        // This completes the `yield`, if any was requested.
        thread_manager.yield_active_thread = false;

        if thread_manager.active_thread_ref().is_enabled() {
            return interp_ok(SchedulingAction::ExecuteStep);
        }

        // We have not found a thread to execute.
        if ecx.machine.threads.all_threads().all(|(_id, thread)| thread.is_terminated()) {
            unreachable!("all threads terminated without the main thread terminating?!");
        } else if let Some(sleep_time) = potential_sleep_time {
            // All threads are currently blocked, but we have unexecuted
            // timeout_callbacks, which may unblock some of the threads. Hence,
            // sleep until the first callback.
            interp_ok(SchedulingAction::SleepAndWaitForIo(Some(sleep_time)))
        } else if ecx.any_thread_blocked_on_host() {
            // At least one thread doesn't have a timeout set, and is blocked on host I/O or is waiting on an
            // epoll instance which contains a host source interest. Hence, we sleep indefinitely in the
            // hope that eventually an I/O event happens.
            interp_ok(SchedulingAction::SleepAndWaitForIo(None))
        } else {
            throw_machine_stop!(TerminationInfo::GlobalDeadlock);
        }
    }
}

impl<'tcx> EvalContextExt<'tcx> for crate::MiriInterpCx<'tcx> {}
pub trait EvalContextExt<'tcx>: crate::MiriInterpCxExt<'tcx> {
    /// Public because this is used by Priroda.
    fn step_current_thread(&mut self) -> InterpResult<'tcx> {
        let ecx = self.eval_context_mut();
        let basic_blocks_before = ecx.machine.basic_block_count;
        let cpu = ecx.machine.threads.active_cpu;
        let thread = ecx.machine.threads.active_thread();

        // A user program computed on this CPU until now (`start_user_run`).
        if ecx.kmiri_user_step_go_on(cpu)? {
            return interp_ok(());
        }

        // A user program that is a Rust function runs: no interrupt is delivered in it.
        let user_flow = ecx.in_user_flow();
        if user_flow && ecx.user_flow_arrives() {
            // It is at a point that no step of its own led to.
            ecx.user_flow_point(cpu, false)?;
            if ecx.machine.threads.switch_requested() {
                return interp_ok(());
            }
        }

        // A CPU that waited for an interrupt takes it before it goes on.
        if std::mem::take(&mut ecx.machine.irqs.cpus[cpu].was_waiting)
            && ecx.deliver_pending_irq(cpu)?
        {
            return interp_ok(());
        }

        let stepped = ecx.step()?;
        if !stepped && user_flow {
            // A handler returned: what it interrupted goes on.
            ecx.user_flow_returned()?;
            ecx.terminate_active_thread(/* for_exit */ false)?;
        } else if !stepped {
            // The stack is empty. See if this thread can do something else.
            match ecx.run_on_stack_empty()? {
                Poll::Pending => {} // keep going
                Poll::Ready(()) => {
                    ecx.terminate_active_thread(/* for_exit */ false)?;
                }
            }
        }

        let blocks_executed = ecx.machine.basic_block_count - basic_blocks_before;
        ecx.machine.step_count += 1;
        let returned = ecx.machine.finish_irq_if_returned(thread, cpu);
        if let Some(active) = &returned
            && ecx.machine.irq_config.trace()
        {
            eprintln!(
                "KMiri IRQ: event={} cpu={cpu} action=returned source={} block_count={}",
                active.event_id, active.source, ecx.machine.basic_block_count,
            );
        }

        // With `unit = "basic_block"`, `before_terminator` raises the interrupts
        // of the injection counters before the terminator executes, and pending
        // interrupts are delivered after a step that executed a terminator, at
        // the start of a block. With `unit = "statement"`, both happen after
        // every step, except that the step that returns from a handler is not
        // one of the interrupted code and raises nothing: otherwise an interrupt
        // every step would come back before the interrupted code takes a step. An
        // interrupt that an `[[irq.inject]]` entry delivers at a program point
        // is delivered there whatever the unit.
        let statement_unit = ecx.machine.irq_config.unit() == mirch::IrqUnit::Statement;
        if statement_unit && returned.is_none() {
            mirch::tick_irq_knobs(ecx)?;
        }
        if user_flow {
            // User mode takes every interrupt: the program stops, and the kernel
            // lets it in. Not if it stops for something else in this step.
            if !ecx.machine.threads.switch_requested() {
                ecx.user_flow_point(cpu, blocks_executed != 0 || statement_unit)?;
            }
            return interp_ok(());
        }
        crate::snapshot::snapshot_point_reached(ecx, returned.is_some())?;
        let at_point = mirch::irq_point_reached(ecx, cpu, returned.is_some(), false)?;
        mirch::smp_switch_point_reached(ecx, cpu, returned.is_some());
        if let Some(irq) = at_point {
            ecx.deliver_irq(cpu, irq)?;
        } else if blocks_executed != 0 || statement_unit {
            ecx.deliver_pending_irq(cpu)?;
        }

        interp_ok(())
    }

    /// Delivers the first interrupt pending for CPU `cpu`, the active one, if
    /// it takes interrupts now. Returns whether there was one.
    fn deliver_pending_irq(&mut self, cpu: usize) -> InterpResult<'tcx, bool> {
        let ecx = self.eval_context_mut();
        if !ecx.machine.irqs.cpus[cpu].enabled {
            return interp_ok(false);
        }
        let Some(source) = ecx.machine.deliverable_irq(cpu) else { return interp_ok(false) };
        // The context may be unwinding or have ended.
        if ecx.active_thread_stack().last().is_none_or(|frame| frame.current_loc().is_right()) {
            return interp_ok(false);
        }
        let irq = ecx.machine.take_irq(cpu, source);
        ecx.deliver_irq(cpu, irq)?;
        interp_ok(true)
    }

    /// Calls the interrupt entry of the kernel for `irq` on CPU `cpu`, the
    /// active one, between two steps of the context it runs. The interrupted
    /// frame stays where it is, so the handler returns to the step that was
    /// next.
    fn deliver_irq(&mut self, cpu: usize, irq: mirch::TakenIrq) -> InterpResult<'tcx> {
        let ecx = self.eval_context_mut();
        let mirch::TakenIrq { source, event_id, clock } = irq;
        if let Some(clock) = clock {
            ecx.acquire_clock(&clock)?;
        }
        // What the devices did by DMA before one of them interrupts happens
        // before what the CPU does after it takes the interrupt. Which device
        // sent this one is not looked at.
        if let mirch::IrqSource::Line(_) = source {
            ecx.devices_to_thread();
        }
        let Some(entry) = ecx.machine.irq_entry else {
            throw_machine_stop!(TerminationInfo::Abort(format!(
                "an interrupt ({source}) arrived on CPU {cpu} with interrupts on, but the kernel registered no interrupt entry (`kern_miri_register_irq_entry`)"
            )));
        };
        let stack_depth = ecx.active_thread_stack().len();
        let loc = ecx.active_thread_stack().last().unwrap().current_loc().left().unwrap();
        // In a handler that turned interrupts on, the interrupt nests.
        let depth = ecx.machine.cpu_irq_depth(cpu);
        let thread = ecx.machine.threads.active_thread();
        ecx.machine.irq_active.entry(thread).or_default().push(crate::machine::ActiveIrq {
            event_id,
            source,
            stack_depth,
        });
        ecx.machine.irqs.cpus[cpu].enabled = false;
        if ecx.machine.irq_config.trace() {
            eprintln!(
                "KMiri IRQ: event={event_id} cpu={cpu} thread={thread:?} action=delivered source={source} global_block_count={} return_block={}{}{}",
                ecx.machine.basic_block_count,
                loc.block.index(),
                if loc.statement_index != 0 {
                    format!(" statement={}", loc.statement_index)
                } else {
                    String::new()
                },
                if depth != 0 { format!(" nested={depth}") } else { String::new() },
            );
        }
        let (kind, line) = source.entry_args();
        let u32_layout = ecx.machine.layouts.u32;
        ecx.call_function(
            entry,
            ExternAbi::Rust,
            &[ImmTy::from_uint(kind, u32_layout), ImmTy::from_uint(line, u32_layout)],
            None,
            // Unused: `irq_resume` makes the return resume the interrupted
            // frame where it stopped (`after_stack_pop`).
            ReturnContinuation::Goto {
                ret: Some(loc.block),
                unwind: mir::UnwindAction::Continue,
            },
        )?;
        ecx.frame_mut().extra.irq_resume = true;
        interp_ok(())
    }

    /// Run the core interpreter loop. Returns only when an interrupt occurs (an error or program
    /// termination).
    fn run_threads(&mut self) -> InterpResult<'tcx, !> {
        let ecx = self.eval_context_mut();
        loop {
            if CTRL_C_RECEIVED.load(Ordering::Relaxed) {
                ecx.machine.handle_abnormal_termination();
                throw_machine_stop!(TerminationInfo::Interrupted);
            }
            match ecx.schedule()? {
                SchedulingAction::ExecuteStep => {
                    if let Some(paddr) = ecx.machine.pt_checker {
                        let page_start_paddr = paddr & !(mirch::page_size() - 1);
                        if let PageState::Typed { .. } =
                            mirch::physical_mem().page_states[page_start_paddr / mirch::page_size()]
                        {
                            let _global_states = ecx.machine.alloc_addresses.borrow();
                            //..todo!()
                        }
                        ecx.machine.pt_checker = None;
                    }

                    let step = ecx.step_current_thread();
                    // An access through a stale TLB entry is reported before an
                    // error that followed from it.
                    if let Err(err) = mirch::check_stale_tlb_use(&ecx.machine).report_err() {
                        step.discard_err();
                        return Err(err).into();
                    }
                    step?;
                    if let Some(handle) = &ecx.machine.debugger {
                        let stack = ecx.active_thread_stack();
                        if !stack.is_empty() {
                            handle.send(ecx);

                            match handle.wait_for_command(ecx) {
                                debugger::Quit::No => (),
                                debugger::Quit::Yes => {
                                    ecx.machine.handle_abnormal_termination();
                                    throw_machine_stop!(TerminationInfo::Interrupted)
                                }
                                debugger::Quit::YesWithErr(err) => {
                                    use std::io::Write;
                                    let file = std::fs::File::create("miri-debugger.log").unwrap();
                                    writeln!(&file, "Debugger exited with error:\n{err}").unwrap();
                                    ecx.machine.handle_abnormal_termination();
                                    throw_machine_stop!(TerminationInfo::Interrupted)
                                }
                            }
                        }
                    }
                }
                SchedulingAction::SleepAndWaitForIo(duration) => {
                    if ecx.machine.communicate() {
                        // When we're running with isolation disabled, instead of
                        // strictly sleeping the duration we allow waking up
                        // early for I/O events from the OS.

                        ecx.poll_and_unblock(duration)?;
                    } else {
                        let duration = duration.expect(
                            "Infinite sleep should not be triggered when isolation is enabled",
                        );
                        ecx.machine.monotonic_clock.sleep(duration);
                    }
                }
            }
        }
    }
}
