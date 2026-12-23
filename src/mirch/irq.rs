//! The interrupts of the machine: for each CPU a timer and an inter-processor
//! interrupt (IPI), and the interrupt lines of the devices on the bus
//! (`bus.rs`), each named by its number.
//!
//! No interrupt controller or timer device of an architecture is modelled: a
//! kernel's port sets a CPU's timer (`kern_miri_timer_set`), interrupts another
//! CPU (`kern_miri_ipi_send`) and masks and acknowledges the device lines
//! (`kern_miri_irq_line_*`) through primitives, and every interrupt
//! reaches the one entry it registered (`kern_miri_register_irq_entry`), called
//! with what it is (`IrqSource::entry_args`).
//!
//! - The timer of a CPU is a level: pending while the time (`clock.rs`) is at
//!   or past its deadline. It starts off (deadline `u64::MAX`).
//! - The IPI of a CPU is an event: sending it again before the CPU took it
//!   changes nothing but that what the second sender did before also happens
//!   before the handler. Taking it clears it.
//! - The line of a device is active while the device's interrupt status is not
//!   0. It is delivered to CPU 0 (`LINE_CPU`), and the kernel cannot route it
//!   to another, if it is active, not masked and not in service; taking it
//!   puts it in service, until the kernel acknowledges it. Every line starts
//!   masked.
//!
//! A CPU takes an interrupt that is pending for it when its interrupt flag is
//! on, which taking it turns off and returning from the handler turns on
//! again. Of several, it takes the IPI first, then the timer, then the line
//! with the lowest number. A CPU that waits for an interrupt
//! (`kern_miri_wait_for_interrupt`) wakes when one is pending for it, whatever
//! its flag, and takes it before it goes on if the flag is on.
//!
//! The registered entry is for the interrupts of kernel code. A CPU in user mode
//! takes interrupts whatever its flag, and `kern_miri_user_step` returns with
//! them (`shims/kmiri_user.rs`).
//!
//! The `[irq]` section of the KMiri config can make a timer expire early and
//! raise a line that its device does not raise (`tick_irq_knobs`), and deliver
//! or hold back an interrupt at a program point (`irq_points.rs`).

use std::collections::BTreeMap;
use std::fmt;

use rand::RngExt;
use serde::Deserialize;

use super::{IrqUnit, advance_due_devices};
use crate::concurrency::VClock;
use crate::*;

/// What an interrupt comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "IrqSourceToml")]
pub enum IrqSource {
    /// The timer of the CPU.
    Timer,
    /// An inter-processor interrupt.
    Ipi,
    /// The interrupt line of a device.
    Line(u32),
}

/// An interrupt source in the KMiri config: `"timer"`, `"ipi"` or the number
/// of a line.
#[derive(Deserialize)]
#[serde(untagged)]
enum IrqSourceToml {
    Line(u32),
    Name(String),
}

impl TryFrom<IrqSourceToml> for IrqSource {
    type Error = String;

    fn try_from(source: IrqSourceToml) -> Result<Self, String> {
        match source {
            IrqSourceToml::Line(line) => Ok(IrqSource::Line(line)),
            IrqSourceToml::Name(name) =>
                match name.as_str() {
                    "timer" => Ok(IrqSource::Timer),
                    "ipi" => Ok(IrqSource::Ipi),
                    _ =>
                        Err(format!(
                            "an interrupt source is \"timer\", \"ipi\" or the number of a line, not \"{name}\""
                        )),
                },
        }
    }
}

impl IrqSource {
    /// The arguments `(kind, line)` of the interrupt entry.
    pub fn entry_args(self) -> (u32, u32) {
        match self {
            IrqSource::Timer => (0, 0),
            IrqSource::Ipi => (1, 0),
            IrqSource::Line(line) => (2, line),
        }
    }
}

/// As the trace of `[irq]` names it.
impl fmt::Display for IrqSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IrqSource::Timer => write!(f, "timer"),
            IrqSource::Ipi => write!(f, "ipi"),
            IrqSource::Line(line) => write!(f, "line{line}"),
        }
    }
}

/// The interrupt state of a CPU.
pub struct CpuIrqs {
    /// The interrupt flag. A CPU comes out of reset with it off.
    pub enabled: bool,
    /// When its timer expires; `u64::MAX` if it is off.
    pub deadline: u64,
    /// The pending IPI, with the clock of its senders (`None` without a data
    /// race detector).
    ipi: Option<Option<VClock>>,
    /// The CPU stopped until an interrupt came: it takes the interrupt before
    /// its next step.
    pub was_waiting: bool,
}

/// The CPU that takes the interrupts of the devices.
const LINE_CPU: usize = 0;

/// The state of a device's interrupt line.
struct Line {
    masked: bool,
    in_service: bool,
    /// The device's interrupt status is not 0, when it last acted.
    active: bool,
    /// The config raised it (`random_sources`), until it is delivered.
    injected: bool,
}

/// The interrupts of the machine.
pub struct Irqs {
    pub cpus: Vec<CpuIrqs>,
    /// The lines that a device is on.
    lines: BTreeMap<u32, Line>,
    next_event_id: u64,
}

/// An interrupt that a CPU takes.
pub struct TakenIrq {
    pub source: IrqSource,
    /// Numbers the interrupts for the trace.
    pub event_id: u64,
    /// What happened before it was sent.
    pub clock: Option<VClock>,
}

impl Irqs {
    /// The interrupts of `num_cpus` CPUs and devices on `lines`.
    pub fn new(num_cpus: usize, lines: impl Iterator<Item = u32>) -> Self {
        let cpus = (0..num_cpus)
            .map(|_| {
                CpuIrqs { enabled: false, deadline: u64::MAX, ipi: None, was_waiting: false }
            })
            .collect();
        let line = Line { masked: true, in_service: false, active: false, injected: false };
        let lines = lines.map(|number| (number, Line { ..line })).collect();
        Irqs { cpus, lines, next_event_id: 0 }
    }

    fn line_pending(&self, cpu: usize, line: &Line) -> bool {
        cpu == LINE_CPU && !line.masked && !line.in_service && (line.active || line.injected)
    }
}

impl<'tcx> MiriMachine<'tcx> {
    /// The interrupts pending for CPU `cpu`, in the order it takes them.
    fn pending_irqs(&self, cpu: usize) -> impl Iterator<Item = IrqSource> + '_ {
        let state = &self.irqs.cpus[cpu];
        let ipi = state.ipi.is_some().then_some(IrqSource::Ipi);
        let timer = (state.deadline != u64::MAX && self.time_now() >= state.deadline)
            .then_some(IrqSource::Timer);
        let lines = self
            .irqs
            .lines
            .iter()
            .filter(move |(_, line)| self.irqs.line_pending(cpu, line))
            .map(|(&number, _)| IrqSource::Line(number));
        ipi.into_iter().chain(timer).chain(lines)
    }

    /// Whether the interrupt `source` is pending for CPU `cpu`.
    pub(crate) fn irq_source_pending(&self, cpu: usize, source: IrqSource) -> bool {
        self.pending_irqs(cpu).any(|pending| pending == source)
    }

    /// Whether an interrupt is pending for CPU `cpu`.
    pub(crate) fn irq_pending(&self, cpu: usize) -> bool {
        self.pending_irqs(cpu).next().is_some()
    }

    /// The interrupt that CPU `cpu` takes if its flag is on: the first pending
    /// one that no `[[irq.inject]]` entry holds back.
    pub(crate) fn deliverable_irq(&self, cpu: usize) -> Option<IrqSource> {
        self.pending_irqs(cpu).find(|&source| !self.irq_points.holds(source))
    }

    /// CPU `cpu` takes the interrupt `source`: an IPI is no longer pending, a
    /// line is in service. A timer stays pending until its deadline changes.
    pub(crate) fn take_irq(&mut self, cpu: usize, source: IrqSource) -> TakenIrq {
        let clock = match source {
            IrqSource::Timer => None,
            IrqSource::Ipi => self.irqs.cpus[cpu].ipi.take().flatten(),
            IrqSource::Line(number) => {
                let line = self.irqs.lines.get_mut(&number).unwrap();
                line.in_service = true;
                line.injected = false;
                None
            }
        };
        let event_id = self.irqs.next_event_id;
        self.irqs.next_event_id = event_id.wrapping_add(1);
        TakenIrq { source, event_id, clock }
    }

    /// Sends CPU `cpu` an IPI. What `clock` says happened before happens before
    /// its handler. A CPU that has stopped (`kern_miri_cpu_stop`) ignores it.
    pub(crate) fn send_ipi(&mut self, cpu: usize, clock: Option<VClock>) {
        if self.threads.is_cpu_halted_for_good(cpu) {
            return;
        }
        match (self.irqs.cpus[cpu].ipi.get_or_insert_default(), clock) {
            (Some(senders), Some(clock)) => senders.join(&clock),
            (senders, clock) => *senders = clock,
        }
    }

    /// Whether a device is on line `line`; a use of another line by the kernel
    /// (`what`) does nothing, which the trace of `[irq]` says.
    pub(crate) fn irq_line_exists(&self, line: u32, what: &str) -> bool {
        let exists = self.irqs.lines.contains_key(&line);
        if !exists && self.irq_config.trace() {
            eprintln!("KMiri IRQ: action={what} line={line} reason=no-device-on-line");
        }
        exists
    }

    pub(crate) fn set_irq_line_masked(&mut self, line: u32, masked: bool) {
        self.irqs.lines.get_mut(&line).unwrap().masked = masked;
    }

    pub(crate) fn ack_irq_line(&mut self, line: u32) {
        self.irqs.lines.get_mut(&line).unwrap().in_service = false;
    }

    /// Looks at the interrupt status of every device, after they acted.
    pub(crate) fn update_irq_lines(&mut self) {
        for device in self.devices.iter().flatten() {
            if let Some(line) = self.irqs.lines.get_mut(&device.irq_line()) {
                line.active = device.irq_active();
            }
        }
    }

    /// Wakes the CPUs that wait for an interrupt and have one
    /// (`irq_wakes`). Before each basic block.
    pub(crate) fn wake_waiting_cpus(&mut self) {
        for cpu in 0..self.threads.num_cpus() {
            if self.threads.is_cpu_halted(cpu) && self.irq_wakes(cpu) {
                self.threads.set_cpu_halted(cpu, false);
            }
        }
    }

    /// Whether an interrupt that a config names can arrive at CPU `cpu` now,
    /// raised by the config rather than by the machine: its timer, which
    /// expires early, if it is on; a line if it could be delivered to the CPU
    /// were it active. An IPI that nobody sent never arrives.
    pub(crate) fn can_raise(&self, cpu: usize, source: IrqSource) -> bool {
        match source {
            IrqSource::Timer => self.irqs.cpus[cpu].deadline != u64::MAX,
            IrqSource::Ipi => false,
            IrqSource::Line(number) =>
                self.irqs.lines.get(&number).is_some_and(|line| {
                    cpu == LINE_CPU && !line.masked && !line.in_service
                }),
        }
    }

    /// Raises the interrupt `source` of CPU `cpu` for the config
    /// (`can_raise`), which makes it pending: time moves on to the deadline of
    /// the timer if that has not come yet; a line is raised until it is
    /// delivered. The devices are not brought up to the new time.
    pub(crate) fn raise_irq(&mut self, cpu: usize, source: IrqSource) {
        match source {
            IrqSource::Timer => {
                let deadline = self.irqs.cpus[cpu].deadline;
                if deadline > self.time_now() {
                    self.clock.set(deadline, self.basic_block_count);
                }
            }
            IrqSource::Ipi => unreachable!("the config cannot raise an IPI"),
            IrqSource::Line(number) => self.irqs.lines.get_mut(&number).unwrap().injected = true,
        }
        if self.irq_config.trace() {
            eprintln!(
                "KMiri IRQ: cpu={cpu} action=raised source={source} time={} block={}{}",
                self.time_now(),
                self.basic_block_count,
                if self.irq_config.unit() == IrqUnit::Statement {
                    format!(" step={}", self.step_count)
                } else {
                    String::new()
                },
            );
        }
    }

    /// What the injection counters of `[irq]` count up to now (`unit`).
    fn irq_count(&self) -> u64 {
        match self.irq_config.unit() {
            IrqUnit::BasicBlock => self.basic_block_count,
            IrqUnit::Statement => self.step_count,
        }
    }

    /// The interrupt that the injection counters of `[irq]` raise for CPU `cpu`
    /// now, if any: its timer, or for a random injection one of
    /// `random_sources` if given.
    fn knob_irq(&mut self, cpu: usize) -> Option<IrqSource> {
        // A tick while a handler runs with interrupts off is dropped, not kept
        // pending until the handler returns; else a tick every few blocks would
        // leave the interrupted code or user program no step. A handler that turns interrupts
        // on can take the tick there (a nested interrupt).
        if (self.cpu_in_irq(cpu) || self.cpu_in_user_irq(cpu)) && !self.irqs.cpus[cpu].enabled {
            return None;
        }
        let count = self.irq_count();
        let interval = self.irq_config.tick_interval_basic_blocks();
        let periodic = interval != 0
            && count.wrapping_add(self.periodic_tick_phase).is_multiple_of(interval);
        let fixed = self.irq_config.inject_at_basic_blocks().contains(&count);
        let random = self.irq_config.random_injection_rate() > 0.0
            && self.irq_rng.random_bool(self.irq_config.random_injection_rate());
        if !(periodic || fixed || random) {
            return None;
        }
        self.irq_entry?;
        let sources = self.irq_config.random_sources();
        let source = if periodic || fixed || sources.is_empty() {
            IrqSource::Timer
        } else {
            sources[self.irq_rng.random_range(0..sources.len())]
        };
        self.can_raise(cpu, source).then_some(source)
    }
}

/// Raises what the injection counters of `[irq]` give the active CPU and the
/// CPUs that wait for an interrupt. This runs before every terminator, or with
/// `unit = "statement"` after every step.
pub fn tick_irq_knobs<'tcx>(this: &mut MiriInterpCx<'tcx>) -> InterpResult<'tcx> {
    let active_cpu = this.machine.threads.active_cpu;
    for cpu in 0..this.machine.threads.num_cpus() {
        if (cpu == active_cpu || this.machine.threads.is_cpu_halted(cpu))
            && !this.machine.threads.is_cpu_halted_for_good(cpu)
            && let Some(source) = this.machine.knob_irq(cpu)
        {
            this.machine.raise_irq(cpu, source);
        }
    }
    // Time may have moved on.
    advance_due_devices(this)
}
