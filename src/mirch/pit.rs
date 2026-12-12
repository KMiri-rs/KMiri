//! The programmable interval timer (PIT, Intel 8254) of KMiri's x86 machine,
//! at I/O ports 0x40 to 0x43, with the gate and the output of its channel 2
//! at port 0x61, as QEMU's `hw/timer/i8254.c` and `hw/audio/pcspk.c` model
//! them on the PC machines (QEMU 10.1): the devices QEMU uses under TCG, and
//! under KVM with `kernel-irqchip=split`, as Asterinas runs it. `[pit]` in the
//! KMiri config adds it. No Rust crate models this chip outside a whole
//! virtual machine monitor, so the model is written here.
//!
//! The chip has three channels, each a 16-bit counter that counts down at
//! 1 193 182 Hz from the count the kernel loads; the machine clock
//! (`clock.rs`) counts nanoseconds. Port 0x43 takes the control word: the
//! channel (bits 6 and 7), how the counter is read and written (bits 4 and 5:
//! low byte, high byte, or low then high; 0 latches the count for the next
//! read), and the mode (bits 1 to 3). With 3 as the channel it is the
//! read-back command, which latches the count or the status byte (the output,
//! the access, the mode) of the channels it names. Ports 0x40 to 0x42 load
//! and read the counters of channels 0 to 2; a count of 0 stands for 65536.
//! A read of port 0x43 gives 0. Accesses are one byte wide.
//!
//! The output of a channel `d` ticks after its count `n` was loaded, as QEMU
//! computes it: in modes 0 and 1 it is high once `d` reaches `n`; in mode 2
//! (rate generator) it is high for the tick at each multiple of `n`; in mode
//! 3 (square wave) for the first half of each period of `n` ticks; in modes
//! 4 and 5 for the tick at `n`. The count read is `n - d` in modes 0, 1, 4
//! and 5, `n - d % n` in mode 2 and `n - 2 * d % n` in mode 3.
//!
//! Channel 0's output is ISA IRQ 0, which reaches pin 2 of the I/O APIC
//! (`ioapic.rs`), as on QEMU; with `[pit]` the MADT (`acpi.rs`) has the
//! interrupt source override that says so, as on QEMU's PC machines. The
//! output is brought up to date, and its pin asserted if it is then high,
//! when the count is loaded and at each change that QEMU's timer finds. That
//! timer converts ticks to nanoseconds rounding down, so it comes a tick
//! early and looks again a nanosecond or a tick later: in modes 0 and 1 the
//! pin is asserted once, `n` ticks after the load; in mode 2 once a period,
//! one tick after each multiple of `n`; in mode 3 when the count is loaded,
//! at the start of each later period, and once more half a period after each
//! of these, when QEMU finds the output still high. In modes 4 and 5 QEMU
//! sets the line at `n` ticks and again a tick later; its CPU takes one
//! interrupt for the two, so the pin is asserted once. These are the
//! interrupts a bare-metal guest counts on QEMU 10.2.1 (q35, TCG) through
//! the I/O APIC, in each mode (`dev/qemu-reference/pit`);
//! `tests/pass/kmiri/pit-qemu-counts.rs` counts the same ones. While the HPET (`hpet.rs`) has legacy replacement routing on, its
//! timer 0 has pin 2 and channel 0 asserts nothing, as on QEMU.
//!
//! Port 0x61: bit 0 is the gate of channel 2, bit 1 the speaker data bit
//! (kept, with no speaker behind it); a read also gives channel 2's output in
//! bit 5, and bit 4 changes with every read (the refresh clock, as on QEMU).
//! The gates of channels 0 and 1 are always high. A rising gate restarts the
//! count in modes 1, 2, 3 and 5.
//!
//! The chip starts as SeaBIOS, the firmware with which QEMU boots a PC by
//! default, leaves it (`src/hw/timer.c`, `pit_setup`): channel 0 in mode 2
//! with low-then-high access and a count of 65536 (18.2 Hz), loaded at time
//! 0; channels 1 and 2 as QEMU resets them, in mode 3 with a count of 65536,
//! channel 2's gate low.
//!
//! As on QEMU, and unlike the chip: a low gate does not stop the count in
//! modes 0, 2, 3 and 4; a control word does not stop the previous count,
//! which goes on under the new mode until a count is loaded; in modes 1, 4
//! and 5 the output has the levels given above rather than the chip's (high,
//! with a low pulse).
//!
//! Not modelled, and reported when the kernel uses them: BCD counting (QEMU
//! counts in binary whatever the control word says) and the mode numbers 6
//! and 7 (the chip takes them as modes 2 and 3, QEMU does not).

use serde::Deserialize;

use super::bus::{Device, DeviceAccess};
use crate::*;

/// `[pit]` in the KMiri config. The ports and the interrupt line are the
/// PC's; there is nothing to set.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PitConfigToml {}

/// The frequency of the chip's clock input, in Hz (QEMU's `PIT_FREQ`).
const PIT_FREQ: u128 = 1_193_182;
const NS_PER_SEC: u128 = 1_000_000_000;
/// The first of the chip's four ports.
const PORT_BASE: u16 = 0x40;
/// The port with the gate and the output of channel 2.
const PORT_SPEAKER: u16 = 0x61;
/// The I/O APIC pin that ISA IRQ 0 reaches.
pub const PIT_IOAPIC_PIN: u32 = 2;

/// How a counter is read or written (QEMU's `RW_STATE_*`): its high byte, or
/// its low byte then its high byte; with any other value, its low byte.
const RW_MSB: u8 = 2;
const RW_WORD0: u8 = 3;
const RW_WORD1: u8 = 4;

struct Channel {
    /// The count loaded, 1 to 65536.
    count: u64,
    /// The time the count was loaded.
    count_load_time: u64,
    mode: u8,
    gate: bool,
    /// The access of the last control word.
    rw_mode: u8,
    read_state: u8,
    write_state: u8,
    /// The low byte of a count whose high byte is still to come.
    write_latch: u8,
    /// The latched count, and what of it is still to be read (an `RW_*`
    /// value; 0 if no count is latched).
    latched_count: u16,
    count_latched: u8,
    status: u8,
    status_latched: bool,
}

impl Channel {
    /// A channel as QEMU resets it.
    fn reset(gate: bool) -> Self {
        Channel {
            count: 0x10000,
            count_load_time: 0,
            mode: 3,
            gate,
            rw_mode: 0,
            read_state: 0,
            write_state: 0,
            write_latch: 0,
            latched_count: 0,
            count_latched: 0,
            status: 0,
            status_latched: false,
        }
    }

    /// The ticks of the chip's clock between the load of the count and `time`.
    fn elapsed(&self, time: u64) -> u64 {
        (u128::from(time.saturating_sub(self.count_load_time)) * PIT_FREQ / NS_PER_SEC) as u64
    }

    /// The counter at `time` (QEMU's `pit_get_count`); 65536 reads as 0.
    fn counter(&self, time: u64) -> u16 {
        let d = self.elapsed(time);
        let counter = match self.mode {
            0 | 1 | 4 | 5 => self.count.wrapping_sub(d),
            3 => self.count - (2 * d) % self.count,
            _ => self.count - d % self.count,
        };
        counter as u16
    }

    /// The output at `time` (QEMU's `pit_get_out`).
    fn out(&self, time: u64) -> bool {
        let d = self.elapsed(time);
        match self.mode {
            0 | 1 => d >= self.count,
            2 => d % self.count == 0 && d != 0,
            3 => d % self.count < (self.count + 1) >> 1,
            _ => d == self.count,
        }
    }

    /// When the output next changes after `time`, if it will (QEMU's
    /// `pit_get_next_transition_time`).
    fn next_transition(&self, time: u64) -> Option<u64> {
        let (d, count) = (self.elapsed(time), self.count);
        let base = d - d % count;
        let next = match self.mode {
            0 | 1 => (d < count).then_some(count)?,
            2 =>
                if d == base && d != 0 {
                    base + count
                } else {
                    base + count + 1
                },
            3 => {
                let half = (count + 1) >> 1;
                if d - base < half { base + half } else { base + count }
            }
            _ =>
                if d < count {
                    count
                } else if d == count {
                    count + 1
                } else {
                    return None;
                },
        };
        let next = self.count_load_time + (u128::from(next) * NS_PER_SEC / PIT_FREQ) as u64;
        // The conversions round down, so `next` may not be after `time`.
        Some(next.max(time + 1))
    }

    /// Keeps the counter for the next read, unless one is kept already.
    fn latch_count(&mut self, time: u64) {
        if self.count_latched == 0 {
            self.latched_count = self.counter(time);
            self.count_latched = self.rw_mode;
        }
    }
}

pub struct Pit {
    channels: [Channel; 3],
    /// When channel 0's output next changes, if it will and the HPET has not
    /// taken its interrupt.
    next_transition: Option<u64>,
    /// The HPET has legacy replacement routing on.
    irq_disabled: bool,
    /// How many times channel 0 has asserted its pin.
    asserts: u64,
    /// Channel 0, in mode 4 or 5, has asserted its pin for the count loaded.
    strobed: bool,
    /// Bit 1 of port 0x61.
    speaker_data: bool,
    /// Bit 4 of port 0x61, which changes with every read.
    refresh_clock: bool,
}

impl Pit {
    pub fn new(_config: &PitConfigToml) -> Self {
        let mut channels = [Channel::reset(true), Channel::reset(true), Channel::reset(false)];
        // SeaBIOS: channel 0 in mode 2, low byte then high byte, count 0.
        let timer = &mut channels[0];
        timer.mode = 2;
        timer.rw_mode = RW_WORD0;
        timer.read_state = RW_WORD0;
        timer.write_state = RW_WORD0;
        let next_transition = timer.next_transition(0);
        Pit {
            channels,
            next_transition,
            irq_disabled: false,
            asserts: 0,
            strobed: false,
            speaker_data: false,
            refresh_clock: false,
        }
    }

    /// Brings channel 0's output up to `time`, asserting its pin if it is
    /// high, and finds its next change (QEMU's `pit_irq_timer_update`).
    fn update_irq(&mut self, time: u64) {
        if self.irq_disabled {
            return;
        }
        if self.channels[0].out(time) {
            // In modes 4 and 5 QEMU sets the line twice, a tick apart: one
            // interrupt.
            let strobe = matches!(self.channels[0].mode, 4 | 5);
            if !(strobe && self.strobed) {
                self.asserts += 1;
            }
            self.strobed = strobe;
        }
        self.next_transition = self.channels[0].next_transition(time);
    }

    /// Follows the HPET's legacy replacement routing (QEMU's
    /// `pit_irq_control`), then lets channel 0's output change as due by `now`.
    fn catch_up(&mut self, hpet_legacy: bool, now: u64) {
        if hpet_legacy != self.irq_disabled {
            self.irq_disabled = hpet_legacy;
            if hpet_legacy {
                self.next_transition = None;
            } else {
                self.update_irq(now);
            }
        }
        while let Some(time) = self.next_transition.filter(|&time| time <= now) {
            self.update_irq(time);
        }
    }

    fn load_count(&mut self, channel: usize, count: u16, now: u64) {
        let state = &mut self.channels[channel];
        state.count = if count == 0 { 0x10000 } else { count.into() };
        state.count_load_time = now;
        if channel == 0 {
            self.strobed = false;
            self.update_irq(now);
        }
    }

    /// A write of port 0x43.
    fn write_control<'tcx>(&mut self, val: u8, now: u64) -> InterpResult<'tcx> {
        let channel = usize::from(val >> 6);
        if channel == 3 {
            // The read-back command.
            for (index, state) in self.channels.iter_mut().enumerate() {
                if val & (2 << index) == 0 {
                    continue;
                }
                if val & 0x20 == 0 {
                    state.latch_count(now);
                }
                if val & 0x10 == 0 && !state.status_latched {
                    state.status =
                        u8::from(state.out(now)) << 7 | state.rw_mode << 4 | state.mode << 1;
                    state.status_latched = true;
                }
            }
            return interp_ok(());
        }
        let state = &mut self.channels[channel];
        let access = (val >> 4) & 3;
        if access == 0 {
            state.latch_count(now);
            return interp_ok(());
        }
        let mode = (val >> 1) & 7;
        if val & 1 != 0 {
            throw_unsup_format!(
                "PIT: the control word {val:#04x} sets channel {channel} to count in BCD; KMiri does not model that"
            );
        }
        if mode > 5 {
            throw_unsup_format!(
                "PIT: the control word {val:#04x} sets channel {channel} to mode {mode}, which the chip takes as mode {}; KMiri does not model that, use the number of the mode itself",
                mode - 4
            );
        }
        state.rw_mode = access;
        state.read_state = access;
        state.write_state = access;
        state.mode = mode;
        interp_ok(())
    }

    /// A write of the counter port of `channel`.
    fn write_counter(&mut self, channel: usize, val: u8, now: u64) {
        let state = &mut self.channels[channel];
        match state.write_state {
            RW_MSB => self.load_count(channel, u16::from(val) << 8, now),
            RW_WORD0 => {
                state.write_latch = val;
                state.write_state = RW_WORD1;
            }
            RW_WORD1 => {
                let count = u16::from(state.write_latch) | u16::from(val) << 8;
                state.write_state = RW_WORD0;
                self.load_count(channel, count, now);
            }
            _ => self.load_count(channel, val.into(), now),
        }
    }

    /// A read of the counter port of `channel`.
    fn read_counter(&mut self, channel: usize, now: u64) -> u8 {
        let state = &mut self.channels[channel];
        let [low, high] = state.latched_count.to_le_bytes();
        if state.status_latched {
            state.status_latched = false;
            return state.status;
        }
        match state.count_latched {
            0 => {}
            RW_MSB => {
                state.count_latched = 0;
                return high;
            }
            RW_WORD0 => {
                state.count_latched = RW_MSB;
                return low;
            }
            _ => {
                state.count_latched = 0;
                return low;
            }
        }
        let [low, high] = state.counter(now).to_le_bytes();
        match state.read_state {
            RW_MSB => high,
            RW_WORD0 => {
                state.read_state = RW_WORD1;
                low
            }
            RW_WORD1 => {
                state.read_state = RW_WORD0;
                high
            }
            _ => low,
        }
    }

    /// A write of port 0x61: the gate of channel 2 and the speaker data bit.
    fn write_speaker(&mut self, val: u8, now: u64) {
        self.speaker_data = val & 2 != 0;
        let gate = val & 1 != 0;
        let state = &mut self.channels[2];
        // A rising gate restarts the count (QEMU's `pit_set_channel_gate`).
        if matches!(state.mode, 1 | 2 | 3 | 5) && !state.gate && gate {
            state.count_load_time = now;
        }
        state.gate = gate;
    }

    fn read_speaker(&mut self, now: u64) -> u8 {
        self.refresh_clock = !self.refresh_clock;
        let state = &self.channels[2];
        u8::from(state.gate)
            | u8::from(self.speaker_data) << 1
            | u8::from(self.refresh_clock) << 4
            | u8::from(state.out(now)) << 5
    }
}

impl Device for Pit {
    fn window(&self) -> (u64, u64) {
        (0, 0)
    }

    fn port_ranges(&self) -> Vec<(u16, u16)> {
        vec![(PORT_BASE, 4), (PORT_SPEAKER, 1)]
    }

    fn port_access<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        port: u16,
        size: u64,
        value: Option<u32>,
    ) -> InterpResult<'tcx, u32> {
        if size != 1 {
            throw_unsup_format!(
                "PIT: a {size}-byte access at port {port:#x}; its registers are one byte at ports 0x40 to 0x43 and 0x61"
            );
        }
        let now = this.machine.time_now();
        let read = match (port, value) {
            (PORT_SPEAKER, None) => self.read_speaker(now),
            (PORT_SPEAKER, Some(val)) => {
                self.write_speaker(val as u8, now);
                0
            }
            // The control word cannot be read.
            (0x43, None) => 0,
            (0x43, Some(val)) => {
                self.write_control(val as u8, now)?;
                0
            }
            (_, None) => self.read_counter(usize::from(port - PORT_BASE), now),
            (_, Some(val)) => {
                self.write_counter(usize::from(port - PORT_BASE), val as u8, now);
                0
            }
        };
        interp_ok(u32::from(read))
    }

    fn access<'tcx>(
        &mut self,
        _this: &mut MiriInterpCx<'tcx>,
        _access: &DeviceAccess<'tcx>,
        _value: Option<u64>,
    ) -> InterpResult<'tcx, u64> {
        unreachable!("the PIT has no register window")
    }

    fn irq_line(&self) -> Option<u32> {
        Some(PIT_IOAPIC_PIN)
    }

    fn irq_asserts(&self) -> u64 {
        self.asserts
    }

    fn next_event(&self) -> Option<u64> {
        self.next_transition
    }

    fn advance<'tcx>(&mut self, this: &mut MiriInterpCx<'tcx>, now: u64) -> InterpResult<'tcx> {
        self.catch_up(this.machine.hpet_legacy, now);
        interp_ok(())
    }
}
