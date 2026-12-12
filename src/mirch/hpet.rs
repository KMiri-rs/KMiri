//! The high precision event timer (HPET) of KMiri's x86 machine, at the
//! address that `[hpet]` in the KMiri config gives (0xfed0_0000 by default),
//! on the device bus (`bus.rs`), as QEMU's `hw/timer/hpet.c` models the HPET
//! of its PC machines. The ACPI tables (`acpi.rs`) describe it in an HPET
//! table, where a kernel finds it as on QEMU.
//!
//! The registers are 64 bits wide and are reached with 4- or 8-byte accesses
//! (a 4-byte access reaches one half): 0x000 the capabilities (revision 1,
//! `timers` - 1 as the number of the last timer, a 64-bit counter, legacy
//! replacement routing, vendor 0x8086, and a period of 10 ns: the counter
//! runs at 100 MHz, as on QEMU), 0x010 the configuration (bit 0 enables the
//! counter, bit 1 the legacy replacement routing), 0x020 the interrupt status,
//! 0x0f0 the main counter, and for timer `n` at 0x100 + 0x20 * `n` its
//! configuration, comparator and FSB route. Other offsets read 0 and ignore
//! writes.
//!
//! The main counter advances with the machine clock (`clock.rs`, a nanosecond
//! per tick) while the HPET is enabled, and holds its value while it is not;
//! it can be written while the HPET is disabled. A timer whose interrupt is
//! enabled fires when the counter reaches its comparator (at once if the
//! comparator is already behind the counter, by the signed difference, as on
//! QEMU); a periodic timer then adds its period to the comparator until the
//! comparator is ahead of the counter again. Writing the comparator of a
//! periodic timer sets its period, and also the comparator if the timer's
//! "value set" bit is set, which the write clears.
//!
//! A timer fires by asserting an I/O APIC pin (`ioapic.rs`): with legacy
//! replacement routing, timer 0 the pin of ISA IRQ 0 (pin 2, which QEMU's
//! I/O APIC uses for ISA IRQ 0; the PIT of `[pit]`, whose pin it is, then
//! asserts nothing) and timer 1 that of ISA IRQ 8 (pin 8);
//! otherwise the pin in the timer's configuration (route 0 again pin 2, as on
//! QEMU). The configuration of a timer offers the pins in `intcap` (bits
//! 32..64; QEMU's `q35` machine: pins 2, 8 and 16 to 23); as on QEMU, a timer
//! routed to another pin still asserts it.
//!
//! Not modelled, and reported when the kernel uses them: level-triggered
//! timer interrupts (the I/O APIC of KMiri only takes edge-triggered ones),
//! FSB (message) delivery, 32-bit timer mode, and interrupts of two timers on
//! different pins at once: the model drives one line.

use std::collections::BTreeMap;

use serde::Deserialize;

use super::bus::{Device, DeviceAccess};
use crate::*;

/// `[hpet]` in the KMiri config.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HpetConfigToml {
    /// Physical address of the register window.
    #[serde(default = "default_base_addr")]
    pub base_addr: u64,
    /// The number of timers (QEMU's `timers`, 3 by default).
    #[serde(default = "default_timers")]
    pub timers: u8,
    /// The I/O APIC pins that a timer can route to, a bit per pin (QEMU's
    /// `intcap`; on `q35`, 0x00ff_0104).
    #[serde(default = "default_intcap")]
    pub intcap: u32,
}

fn default_base_addr() -> u64 {
    0xfed0_0000
}

fn default_timers() -> u8 {
    3
}

fn default_intcap() -> u32 {
    0x00ff_0104
}

/// The size of the register window.
pub const HPET_WINDOW: u64 = 0x400;
/// The number of timers that fit in the window (QEMU's `HPET_MAX_TIMERS`).
pub const HPET_MAX_TIMERS: u8 = 32;
/// Nanoseconds per counter tick (QEMU's `HPET_CLK_PERIOD`, 10 ns in fs).
const NS_PER_TICK: u64 = 10;
const PERIOD_FS: u64 = 10_000_000;
/// Capabilities other than the number of timers and the period: vendor
/// 0x8086, legacy replacement routing, 64-bit counter, revision 1.
const CAPABILITIES: u32 = 0x8086_a001;

/// The low half of the capabilities register of an HPET with `timers` timers:
/// the event timer block ID of the ACPI HPET table.
fn block_id(timers: u8) -> u32 {
    CAPABILITIES | (u32::from(timers - 1) << 8)
}

/// The event timer block ID of the HPET of `config`.
pub fn hpet_block_id(config: &HpetConfigToml) -> u32 {
    block_id(config.timers)
}

const CFG_ENABLE: u64 = 1 << 0;
const CFG_LEGACY: u64 = 1 << 1;
const CFG_WRITE_MASK: u64 = CFG_ENABLE | CFG_LEGACY;

const TN_TYPE_LEVEL: u64 = 1 << 1;
const TN_ENABLE: u64 = 1 << 2;
const TN_PERIODIC: u64 = 1 << 3;
const TN_PERIODIC_CAP: u64 = 1 << 4;
const TN_SIZE_CAP: u64 = 1 << 5;
const TN_SETVAL: u64 = 1 << 6;
const TN_32BIT: u64 = 1 << 8;
const TN_INT_ROUTE_SHIFT: u64 = 9;
const TN_FSB_ENABLE: u64 = 1 << 14;
/// The bits of a timer's configuration that the kernel can write (QEMU's
/// `HPET_TN_CFG_WRITE_MASK`).
const TN_CFG_WRITE_MASK: u64 = 0x7f4e;

struct Timer {
    config: u64,
    cmp: u64,
    period: u64,
    fsb: u64,
    /// The time at which the timer next fires, if it will.
    due: Option<u64>,
}

pub struct Hpet {
    base_addr: u64,
    config: u64,
    isr: u64,
    /// The counter at `start` (the time the HPET was last enabled), or its
    /// value if the HPET is disabled.
    counter: u64,
    start: u64,
    timers: Vec<Timer>,
    /// The pin that the timers with an enabled interrupt route to.
    line: Option<u32>,
    /// How many times each pin has been asserted. The count is per pin: when
    /// the timers move to another pin (legacy replacement routing, a new
    /// route), what they did on the old one is not the new one's.
    asserts: BTreeMap<u32, u64>,
}

impl Hpet {
    pub fn new(config: &HpetConfigToml) -> Self {
        let timer_config = TN_PERIODIC_CAP | TN_SIZE_CAP | (u64::from(config.intcap) << 32);
        Hpet {
            base_addr: config.base_addr,
            config: 0,
            isr: 0,
            counter: 0,
            start: 0,
            timers: (0..config.timers)
                .map(|_| Timer { config: timer_config, cmp: u64::MAX, period: 0, fsb: 0, due: None })
                .collect(),
            line: None,
            asserts: BTreeMap::new(),
        }
    }

    fn enabled(&self) -> bool {
        self.config & CFG_ENABLE != 0
    }

    /// The main counter at time `now`.
    fn ticks(&self, now: u64) -> u64 {
        if self.enabled() {
            self.counter.wrapping_add((now - self.start) / NS_PER_TICK)
        } else {
            self.counter
        }
    }

    /// The pin that timer `n` asserts.
    fn route(&self, n: usize) -> u32 {
        if self.config & CFG_LEGACY != 0 && n <= 1 {
            return if n == 0 { 2 } else { 8 };
        }
        match ((self.timers[n].config >> TN_INT_ROUTE_SHIFT) & 0x1f) as u32 {
            0 => 2,
            pin => pin,
        }
    }

    /// Recomputes when timer `n` next fires, at time `now`, and checks that
    /// KMiri models how it fires.
    fn arm<'tcx>(&mut self, n: usize, now: u64) -> InterpResult<'tcx> {
        let timer = &self.timers[n];
        if !self.enabled() || timer.config & TN_ENABLE == 0 {
            self.timers[n].due = None;
            return interp_ok(());
        }
        let what = if timer.config & TN_TYPE_LEVEL != 0 {
            Some("a level-triggered interrupt")
        } else if timer.config & TN_FSB_ENABLE != 0 {
            Some("FSB delivery")
        } else if timer.config & TN_32BIT != 0 {
            Some("32-bit mode")
        } else {
            None
        };
        if let Some(what) = what {
            throw_unsup_format!("HPET at {:#x}: timer {n} uses {what}; KMiri does not model that", self.base_addr);
        }
        let pin = self.route(n);
        if self.line.is_some_and(|line| line != pin) {
            throw_unsup_format!(
                "HPET at {:#x}: timer {n} routes to I/O APIC pin {pin} while another timer routes to pin {}; KMiri gives a device one interrupt line",
                self.base_addr,
                self.line.unwrap()
            );
        }
        self.line = Some(pin);
        let cur = self.ticks(now);
        let diff = self.timers[n].cmp.wrapping_sub(cur);
        let diff = if (diff as i64) > 0 { diff } else { 1 };
        // The time at which the counter reaches `cur + diff`.
        let elapsed = now - self.start;
        let next_tick = now + (NS_PER_TICK - elapsed % NS_PER_TICK);
        self.timers[n].due = Some(next_tick + (diff - 1) * NS_PER_TICK);
        interp_ok(())
    }

    /// Recomputes when every timer next fires, and which pin they use.
    fn arm_all<'tcx>(&mut self, now: u64) -> InterpResult<'tcx> {
        self.line = None;
        for n in 0..self.timers.len() {
            self.arm(n, now)?;
        }
        interp_ok(())
    }

    fn read(&self, reg: u64, now: u64) -> u64 {
        match reg {
            0x000 => u64::from(block_id(self.timers.len() as u8)) | (PERIOD_FS << 32),
            0x010 => self.config,
            0x020 => self.isr,
            0x0f0 => self.ticks(now),
            0x100.. => {
                let (n, field) = (((reg - 0x100) / 0x20) as usize, (reg - 0x100) % 0x20);
                let Some(timer) = self.timers.get(n) else { return 0 };
                match field {
                    0x00 => timer.config,
                    0x08 => timer.cmp,
                    0x10 => timer.fsb,
                    _ => 0,
                }
            }
            _ => 0,
        }
    }

    /// Writes `value` to the bits `mask` of register `reg`.
    fn write<'tcx>(&mut self, reg: u64, value: u64, mask: u64, now: u64) -> InterpResult<'tcx> {
        let merge = |old: u64| (old & !mask) | (value & mask);
        match reg {
            0x010 => {
                let was_enabled = self.enabled();
                let new = merge(self.config);
                if !was_enabled && new & CFG_ENABLE != 0 {
                    self.start = now;
                } else if was_enabled && new & CFG_ENABLE == 0 {
                    self.counter = self.ticks(now);
                }
                self.config = (self.config & !CFG_WRITE_MASK) | (new & CFG_WRITE_MASK);
            }
            // Writing 1 clears a status bit; edge-triggered timers set none.
            0x020 => self.isr &= !(value & mask),
            // QEMU keeps a write while the HPET is enabled for when it is
            // disabled again; the running counter does not change.
            0x0f0 =>
                if !self.enabled() {
                    self.counter = merge(self.counter);
                },
            0x100.. => {
                let (n, field) = (((reg - 0x100) / 0x20) as usize, (reg - 0x100) % 0x20);
                let Some(timer) = self.timers.get_mut(n) else { return interp_ok(()) };
                match field {
                    0x00 => {
                        let new = merge(timer.config);
                        timer.config = (timer.config & !TN_CFG_WRITE_MASK) | (new & TN_CFG_WRITE_MASK);
                    }
                    0x08 => {
                        let periodic = timer.config & TN_PERIODIC != 0;
                        if !periodic || timer.config & TN_SETVAL != 0 {
                            timer.cmp = merge(timer.cmp);
                        }
                        if periodic {
                            timer.period = merge(timer.period);
                        }
                        timer.config &= !TN_SETVAL;
                    }
                    0x10 => timer.fsb = merge(timer.fsb),
                    _ => {}
                }
            }
            _ => {}
        }
        self.arm_all(now)
    }
}

impl Device for Hpet {
    fn window(&self) -> (u64, u64) {
        (self.base_addr, HPET_WINDOW)
    }

    fn access<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        access: &DeviceAccess<'tcx>,
        value: Option<u64>,
    ) -> InterpResult<'tcx, u64> {
        let offset = access.paddr.wrapping_sub(self.base_addr);
        if access.paddr < self.base_addr
            || access.end() > self.base_addr + HPET_WINDOW
            || !matches!(access.size, 4 | 8)
            || offset % access.size != 0
            || access.ty.is_some_and(|ty| !ty.is_integral())
        {
            throw_unsup_format!(
                "HPET at {:#x}: a {}-byte access at {:#x}; only aligned 4- and 8-byte integer accesses are modelled",
                self.base_addr,
                access.size,
                access.paddr
            );
        }
        let now = this.machine.time_now();
        let (reg, shift) = (offset & !7, (offset & 4) * 8);
        let mask = if access.size == 8 { u64::MAX } else { 0xffff_ffff << shift };
        match value {
            None => interp_ok((self.read(reg, now) & mask) >> shift),
            Some(value) => {
                self.write(reg, value << shift, mask, now)?;
                // With legacy replacement routing the PIT's channel 0 asserts
                // nothing (`pit.rs`).
                this.machine.hpet_legacy = self.config & CFG_LEGACY != 0;
                this.machine.next_device_event =
                    this.machine.next_device_event.min(self.next_event().unwrap_or(u64::MAX));
                interp_ok(0)
            }
        }
    }

    fn irq_lines(&self) -> Vec<(u32, u64)> {
        self.asserts.iter().map(|(&pin, &asserts)| (pin, asserts)).collect()
    }

    fn next_event(&self) -> Option<u64> {
        self.timers.iter().filter_map(|timer| timer.due).min()
    }

    fn advance<'tcx>(&mut self, _this: &mut MiriInterpCx<'tcx>, now: u64) -> InterpResult<'tcx> {
        for n in 0..self.timers.len() {
            if !self.timers[n].due.is_some_and(|due| due <= now) {
                continue;
            }
            // Edge-triggered: a pulse on the pin.
            *self.asserts.entry(self.route(n)).or_default() += 1;
            let cur = self.ticks(now);
            let timer = &mut self.timers[n];
            if timer.config & TN_PERIODIC != 0 && timer.period != 0 {
                while (cur.wrapping_sub(timer.cmp) as i64) >= 0 {
                    timer.cmp = timer.cmp.wrapping_add(timer.period);
                }
                self.arm(n, now)?;
            } else {
                // A one-shot 64-bit timer fires once.
                timer.due = None;
            }
        }
        interp_ok(())
    }
}
