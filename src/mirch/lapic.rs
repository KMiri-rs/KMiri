//! The local APIC of each CPU in xAPIC mode, at the address that `[lapic]` in
//! the KMiri config gives (0xfee0_0000, where the MADT and `IA32_APIC_BASE`
//! put it), on the device bus (`bus.rs`), as QEMU's `hw/intc/apic.c` models
//! one. Every CPU sees its own local APIC at the same address: an access goes
//! to the local APIC of the CPU that makes it.
//!
//! The registers are 32 bits wide, one per 16 bytes of the 4 KiB window, and
//! are reached with 4-byte accesses at their offsets: 0x20 the ID (the CPU
//! number in bits 24..32 at reset, as KMiri's CPU numbers are the APIC IDs),
//! 0x30 the version (0x50014: version 0x14 with 6 LVT entries, as on QEMU),
//! 0x80 the task priority (TPR), 0xa0 the processor priority (PPR), 0xb0 the
//! end of interrupt (EOI), 0xd0 and 0xe0 the logical destination and its
//! format (LDR, DFR), 0xf0 the spurious interrupt vector (SVR, whose bit 8
//! enables the APIC), 0x200..0x280 the request register (IRR: the vectors
//! pending on the CPU), 0x280 the error status (ESR), 0x300 and 0x310 the
//! interrupt command (ICR), 0x320..0x380 the local vector table (LVT: timer,
//! thermal, performance counter, LINT0, LINT1, error), and 0x380, 0x390 and
//! 0x3e0 the timer's initial count, current count and divide configuration.
//! An access to another offset (0x2f0, the CMCI entry of newer APICs, among
//! them) reads 0, changes nothing, and sets "illegal register address" (bit
//! 7) in the ESR, which then stays set, as on QEMU.
//!
//! The boot CPU's local APIC starts as SeaBIOS, the firmware with which QEMU
//! boots a PC by default, leaves it: enabled (SVR 0x1ff), LINT0 as ExtINT
//! (0x8700) and LINT1 as NMI (0x8400), and the low half of the ICR as the
//! firmware's start-up message to the other CPUs left it (0xc4610). The other
//! CPUs' start as QEMU resets them (disabled, every LVT entry masked); what the
//! firmware leaves there has not been measured. The registers and what they
//! keep of a write are checked against QEMU 10.2.1 by
//! `dev/qemu-reference/lapic` and `tests/pass/kmiri/qemu-ref-lapic.rs`.
//!
//! The timer counts down from the initial count at the machine clock
//! (`clock.rs`, a nanosecond per tick, the 1 GHz bus of QEMU's APIC) divided
//! by the divide configuration. When it reaches zero it sends the vector of
//! the timer's LVT entry to its CPU, unless the entry is masked; in periodic
//! mode it then reloads. A write of the initial count (re)starts it; a write
//! of 0 stops it. The injection counters of `[irq]` make it expire early: time
//! moves on to when it reaches zero (`MiriMachine::local_timer`).
//!
//! A write to the low half of the ICR sends an inter-processor interrupt: a
//! fixed (or lowest-priority) vector to the CPU named in the high half
//! (physical destination mode), to the sender itself, or to every CPU with or
//! without the sender (the destination shorthand). A CPU that has not been
//! started drops it. An INIT level de-assert has no effect, as on CPUs since
//! the P6. The delivery status always reads idle: the message is sent at once.
//!
//! Not modelled, and reported when the kernel uses them: the TSC-deadline
//! timer mode (the CPUID does not offer it), logical destination mode, and the
//! delivery modes SMI, NMI, INIT (assert) and start-up (SIPI), which wake CPUs
//! that KMiri starts otherwise. The in-service register (ISR) reads 0 and EOI
//! has no effect: KMiri delivers an interrupt by calling the kernel's handler,
//! and tracks no vector in service. The trigger mode register (TMR) reads 0:
//! every vector is edge-triggered.

use serde::Deserialize;

use super::bus::{Device, DeviceAccess};
use crate::machine::IrqSource;
use crate::*;

/// `[lapic]` in the KMiri config.
#[derive(Clone, Debug, Deserialize)]
pub struct LapicConfigToml {
    /// Physical address of the register window (`APIC_DEFAULT_ADDRESS`).
    #[serde(default = "default_base_addr")]
    pub base_addr: u64,
}

fn default_base_addr() -> u64 {
    0xfee0_0000
}

/// The size of the register window.
pub const LAPIC_WINDOW: u64 = 0x1000;

const LVT_MASKED: u32 = 1 << 16;
const LVT_TIMER_PERIODIC: u32 = 1 << 17;
const LVT_TIMER_TSC_DEADLINE: u32 = 1 << 18;
const SVR_ENABLE: u32 = 1 << 8;

/// LVT entries, by offset from 0x320: timer, thermal, performance counter,
/// LINT0, LINT1, error.
const LVT_TIMER: usize = 0;
const LVT_LINT0: usize = 3;
const LVT_LINT1: usize = 4;
/// ESR: an access to an offset that is no register.
const ESR_ILLEGAL_ADDRESS: u32 = 1 << 7;

/// The local APIC of one CPU.
#[derive(Clone, Debug)]
struct Lapic {
    id: u32,
    tpr: u32,
    ldr: u32,
    dfr: u32,
    svr: u32,
    icr_high: u32,
    icr_low: u32,
    esr: u32,
    /// Timer, thermal, performance counter, LINT0, LINT1, error.
    lvt: [u32; 6],
    initial_count: u32,
    divide_conf: u32,
    /// The time at which the initial count was written.
    load_time: u64,
    /// The time at which the timer next reaches zero, if it runs.
    next_time: Option<u64>,
}

impl Lapic {
    fn new(cpu: usize) -> Self {
        let mut apic = Self {
            id: (cpu as u32) << 24,
            tpr: 0,
            ldr: 0,
            dfr: 0xffff_ffff,
            svr: 0xff,
            icr_high: 0,
            icr_low: 0,
            esr: 0,
            lvt: [LVT_MASKED; 6],
            initial_count: 0,
            divide_conf: 0,
            load_time: 0,
            next_time: None,
        };
        if cpu == 0 {
            // The boot CPU, as the firmware leaves it.
            apic.svr = 0x1ff;
            apic.icr_low = 0xc4610;
            apic.lvt[LVT_LINT0] = 0x8700;
            apic.lvt[LVT_LINT1] = 0x8400;
        }
        apic
    }

    /// log2 of the bus cycles per count, from the divide configuration
    /// (bits 0, 1 and 3; 0b1011 divides by 1).
    fn count_shift(&self) -> u32 {
        let v = (self.divide_conf & 3) | ((self.divide_conf >> 1) & 4);
        (v + 1) & 7
    }

    fn periodic(&self) -> bool {
        self.lvt[LVT_TIMER] & LVT_TIMER_PERIODIC != 0
    }

    /// The current count at time `now`, as QEMU's `apic_get_current_count`.
    fn current_count(&self, now: u64) -> u32 {
        if self.initial_count == 0 {
            return 0;
        }
        let d = now.saturating_sub(self.load_time) >> self.count_shift();
        let initial = u64::from(self.initial_count);
        let value = if self.periodic() {
            initial - d % (initial + 1)
        } else if d >= initial {
            0
        } else {
            initial - d
        };
        value as u32
    }

    /// The first time after `now` at which the count reaches zero, as QEMU's
    /// `apic_next_timer`.
    fn next_timer(&self, now: u64) -> Option<u64> {
        if self.initial_count == 0 {
            return None;
        }
        let shift = self.count_shift();
        let d = now.saturating_sub(self.load_time) >> shift;
        let period = u64::from(self.initial_count) + 1;
        let d = if self.periodic() {
            (d / period + 1) * period
        } else if d >= u64::from(self.initial_count) {
            return None;
        } else {
            period
        };
        Some(self.load_time + (d << shift))
    }
}

/// The local APICs of all CPUs.
pub struct LocalApics {
    base_addr: u64,
    cpus: Vec<Lapic>,
}

impl LocalApics {
    pub fn new(config: &LapicConfigToml) -> Self {
        Self { base_addr: config.base_addr, cpus: Vec::new() }
    }

    fn cpu(&mut self, cpu: usize) -> &mut Lapic {
        while self.cpus.len() <= cpu {
            let next = self.cpus.len();
            self.cpus.push(Lapic::new(next));
        }
        &mut self.cpus[cpu]
    }

    fn read<'tcx>(&mut self, this: &MiriInterpCx<'tcx>, cpu: usize, reg: u64) -> u32 {
        let now = this.machine.time_now();
        let pending: Vec<u8> =
            this.machine.irq_cpus[cpu].pending.iter().map(|pending| pending.vector).collect();
        let apic = self.cpu(cpu);
        match reg {
            0x02 => apic.id,
            0x03 => 0x0005_0014,
            0x08 | 0x0a => apic.tpr,
            0x0d => apic.ldr,
            0x0e => apic.dfr,
            0x0f => apic.svr,
            0x20..=0x27 => {
                let first = ((reg - 0x20) * 32) as u8;
                pending
                    .iter()
                    .filter(|&&v| v >= first && u32::from(v) < u32::from(first) + 32)
                    .fold(0, |bits, &v| bits | 1 << (v - first))
            }
            0x28 => apic.esr,
            0x30 => apic.icr_low,
            0x31 => apic.icr_high,
            0x32..=0x37 => apic.lvt[(reg - 0x32) as usize],
            0x38 => apic.initial_count,
            0x39 => apic.current_count(now),
            0x3e => apic.divide_conf,
            // The arbitration priority, EOI, and the in-service and trigger
            // mode registers: nothing is in service.
            0x09 | 0x0b | 0x10..=0x1f => 0,
            _ => {
                apic.esr |= ESR_ILLEGAL_ADDRESS;
                0
            }
        }
    }

    fn write<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        cpu: usize,
        reg: u64,
        value: u32,
    ) -> InterpResult<'tcx> {
        let now = this.machine.time_now();
        let base = self.base_addr;
        let apic = self.cpu(cpu);
        match reg {
            0x02 => apic.id = value & 0xff00_0000,
            0x08 => apic.tpr = value & 0xff,
            0x0d => apic.ldr = value & 0xff00_0000,
            0x0e => apic.dfr = value | 0x0fff_ffff,
            0x0f => {
                apic.svr = value & 0x1fff;
                // Clearing the software enable masks every LVT entry.
                if value & SVR_ENABLE == 0 {
                    for entry in &mut apic.lvt {
                        *entry |= LVT_MASKED;
                    }
                }
            }
            0x30 => {
                apic.icr_low = value & !(1 << 12);
                let high = apic.icr_high;
                self.send_ipi(this, cpu, value, high)?;
            }
            0x31 => apic.icr_high = value & 0xff00_0000,
            0x32..=0x37 => {
                let index = (reg - 0x32) as usize;
                let mut value = value;
                if apic.svr & SVR_ENABLE == 0 {
                    value |= LVT_MASKED;
                }
                if index == LVT_TIMER && value & LVT_TIMER_TSC_DEADLINE != 0 {
                    throw_unsup_format!(
                        "local APIC at {base:#x}: the TSC-deadline timer mode is not modelled (the CPUID does not offer it)"
                    );
                }
                apic.lvt[index] = value;
                if index == LVT_TIMER {
                    apic.next_time = apic.next_timer(now);
                }
            }
            0x38 => {
                apic.initial_count = value;
                apic.load_time = now;
                apic.next_time = apic.next_timer(now);
            }
            0x3e => {
                apic.divide_conf = value & 0xb;
                apic.next_time = apic.next_timer(now);
            }
            // The version, the priorities, EOI, the in-service, trigger mode
            // and request registers, ESR and the current count take no write.
            0x03 | 0x09 | 0x0a | 0x0b | 0x10..=0x28 | 0x39 => {}
            _ => apic.esr |= ESR_ILLEGAL_ADDRESS,
        }
        interp_ok(())
    }

    /// Sends the interrupt that a write of `low` to the low half of the ICR of
    /// CPU `from` commands, with `high` in the high half.
    fn send_ipi<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        from: usize,
        low: u32,
        high: u32,
    ) -> InterpResult<'tcx> {
        let base = self.base_addr;
        let vector = low as u8;
        let mode = (low >> 8) & 7;
        let level = low & (1 << 14) != 0;
        let level_triggered = low & (1 << 15) != 0;
        let shorthand = (low >> 18) & 3;
        match mode {
            // Fixed, lowest priority.
            0 | 1 => {}
            // INIT level de-assert.
            5 if !level && level_triggered => return interp_ok(()),
            _ =>
                throw_unsup_format!(
                    "local APIC at {base:#x}: an interrupt command with delivery mode {mode} (ICR {low:#x}) is not modelled; only fixed and lowest-priority vectors and INIT level de-assert are"
                ),
        }
        let num_cpus = this.machine.threads.num_cpus();
        let targets: Vec<usize> = match shorthand {
            0 => {
                if low & (1 << 11) != 0 {
                    throw_unsup_format!(
                        "local APIC at {base:#x}: logical destination mode (ICR {low:#x}) is not modelled"
                    );
                }
                let dest = (high >> 24) as usize;
                if dest == 0xff { (0..num_cpus).collect() } else { vec![dest] }
            }
            1 => vec![from],
            2 => (0..num_cpus).collect(),
            _ => (0..num_cpus).filter(|&cpu| cpu != from).collect(),
        };
        if !this.machine.irq_config.enabled() || this.machine.irq_entry.is_none() {
            throw_unsup_format!(
                "local APIC at {base:#x}: vector {vector} sent while KMiri delivers no interrupts (`[irq] enabled` is false or the kernel registered no entry)"
            );
        }
        let clock = this.release_clock(|clock| clock.clone())?;
        for cpu in targets {
            if cpu < num_cpus && this.machine.threads.is_cpu_started(cpu) {
                this.machine.queue_ipi(cpu, vector, clock.clone());
            }
        }
        interp_ok(())
    }
}

impl Device for LocalApics {
    fn window(&self) -> (u64, u64) {
        (self.base_addr, LAPIC_WINDOW)
    }

    fn access<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        access: &DeviceAccess<'tcx>,
        value: Option<u64>,
    ) -> InterpResult<'tcx, u64> {
        let offset = access.paddr.wrapping_sub(self.base_addr);
        if access.paddr < self.base_addr
            || access.end() > self.base_addr + LAPIC_WINDOW
            || access.size != 4
            || offset % 16 != 0
            || access.ty.is_some_and(|ty| !ty.is_integral())
        {
            throw_unsup_format!(
                "local APIC at {:#x}: a {}-byte access at {:#x}; only 4-byte integer accesses to a register are modelled",
                self.base_addr,
                access.size,
                access.paddr
            );
        }
        let cpu = this.machine.threads.active_cpu;
        let reg = offset / 16;
        match value {
            None => interp_ok(u64::from(self.read(this, cpu, reg))),
            Some(value) => {
                self.write(this, cpu, reg, value as u32)?;
                this.machine.next_device_event =
                    this.machine.next_device_event.min(self.next_event().unwrap_or(u64::MAX));
                interp_ok(0)
            }
        }
    }

    fn next_event(&self) -> Option<u64> {
        self.cpus.iter().filter_map(|apic| apic.next_time).min()
    }

    fn local_timer(&self, cpu: usize) -> Option<(u64, u8)> {
        let apic = self.cpus.get(cpu)?;
        let entry = apic.lvt[LVT_TIMER];
        if entry & LVT_MASKED != 0 {
            return None;
        }
        Some((apic.next_time?, entry as u8))
    }

    fn advance<'tcx>(&mut self, this: &mut MiriInterpCx<'tcx>, now: u64) -> InterpResult<'tcx> {
        for cpu in 0..self.cpus.len() {
            let apic = &mut self.cpus[cpu];
            let Some(time) = apic.next_time else { continue };
            if time > now {
                continue;
            }
            // The count reached zero at `time` (and, if periodic, maybe again
            // since): a local APIC holds one request per vector.
            apic.next_time = apic.next_timer(now);
            let entry = apic.lvt[LVT_TIMER];
            if entry & LVT_MASKED == 0
                && this.machine.irq_config.enabled()
                && this.machine.irq_entry.is_some()
                && this.machine.threads.is_cpu_started(cpu)
            {
                let vector = entry as u8;
                if !this.machine.irq_cpus[cpu].pending.iter().any(|p| p.vector == vector) {
                    this.machine.queue_irq(cpu, vector, IrqSource::Timer);
                }
            }
        }
        interp_ok(())
    }
}
