//! The real-time clock and CMOS memory (Motorola MC146818) of KMiri's x86
//! machine, at I/O ports 0x70 and 0x71, as QEMU's `hw/rtc/mc146818rtc.c`
//! models the one of its PC machines (QEMU 10.2.1): `q35` has it in its ICH9
//! LPC bridge, and `microvm` under TCG has it too. `[rtc]` in the KMiri config
//! adds it; the ACPI tables (`acpi.rs`) then no longer say that the machine
//! has no CMOS RTC. No Rust crate models this chip outside a whole virtual
//! machine monitor, so the model is written here.
//!
//! Port 0x70 selects one of the 128 bytes (bit 7, the NMI mask of a PC's
//! chipset, is dropped, as on QEMU); a read of it gives 0xff. Port 0x71 reads
//! and writes the byte selected. Accesses are one byte wide.
//!
//! Bytes 0 to 9 are the time: the seconds, the alarm seconds, the minutes,
//! the alarm minutes, the hours, the alarm hours, the day of the week (1 for
//! Sunday), the day of the month, the month and the year of the century;
//! byte 0x32 is the century (byte 0x37, IBM's, stands for it). They are in
//! BCD, or in binary with bit 2 (DM) of register B; the hours run from 0 to
//! 23 with bit 1 (24H), else from 1 to 12 with bit 7 for the afternoon. A
//! value of 0xc0 to 0xff in an alarm byte matches any time. Register A (byte
//! 0xa) has UIP (bit 7), the divider (bits 4 to 6) and the rate of the
//! periodic interrupt (bits 0 to 3); register B (0xb) the SET bit (bit 7),
//! which stops the clock while the kernel sets it, the enables of the
//! periodic, alarm and update-ended interrupts (bits 6, 5, 4), SQWE, DM and
//! 24H; register C (0xc) IRQF (bit 7) and the periodic, alarm and
//! update-ended flags (bits 6, 5, 4), and a read of it clears them; register
//! D (0xd) VRT (bit 7, valid RAM and time). C and D ignore writes. The other
//! bytes are memory.
//!
//! The clock counts the machine time (`clock.rs`, a nanosecond per tick),
//! from `base` (seconds since the Unix epoch, UTC) at time 0, as QEMU's does
//! with `-rtc base=...,clock=vm`. Without `base` it starts at the host's
//! time when isolation is off (`-Zmiri-disable-isolation`, as Miri gives the
//! host's time to a program only then), as QEMU's does by default, and
//! otherwise at 2000-01-01 00:00:00 UTC, so that a run is reproducible. As
//! QEMU computes it:
//!
//! - The time bytes read give the clock's time, unless SET is set; writing
//!   one while the clock runs sets the clock to the time the bytes give.
//!   The clock runs while SET is clear and the divider is 0, 1 or 2 (2, the
//!   32.768 kHz time base, is the normal value); with 6 or 7 the divider is
//!   held in reset, and the first update after the reset comes half a
//!   second after it ends.
//! - UIP reads as set during the last 244 µs of each second (8 cycles of
//!   the time base), and stays set from then until the update.
//! - At each second, the update sets the update-ended flag, and the alarm
//!   flag if the time has reached the alarm. With bit 6 (PIE) of register B,
//!   the periodic flag is set every 2^(rate - 1) cycles of the time base
//!   (rates 1 and 2 count as 8 and 9; rate 0 is off).
//! - A flag set while register B enables it sets IRQF and asserts ISA IRQ 8,
//!   pin 8 of the I/O APIC (`ioapic.rs`), as does enabling a flag that is
//!   already set. While the HPET (`hpet.rs`) has legacy replacement routing
//!   on, the pin is its timer 1's and the clock asserts nothing; when the
//!   routing ends, the pin is asserted if the clock's line is still high
//!   (IRQF set and register C not yet read), as on QEMU.
//!
//! The memory starts as QEMU leaves it for the firmware
//! (`pc_cmos_init_late`, `microvm_set_rtc`, `x86_rtc_set_cpus_count`): the
//! sizes of the base memory (0x15, 0x16), of the extended memory below 64
//! MiB (0x17, 0x18, and 0x30, 0x31), of the memory from 16 MiB to 4 GiB
//! (0x34, 0x35) and above 4 GiB (0x5b to 0x5d), for the `total_mem_size`
//! bytes of RAM from address 0; the number of CPUs less one (0x5f); and
//! with q35's ACPI tables (`[acpi] hardware_reduced = false`) q35's boot
//! order (0x3d and 0x38: disk, floppy, CD-ROM) and its equipment byte (0x14:
//! an FPU and a PS/2 mouse). Registers A to D start as QEMU resets them and
//! SeaBIOS leaves them: 0x26, 0x02, 0 and 0x80.
//!
//! As on QEMU, and unlike the chip: the periodic flag is never set while
//! PIE is clear, the periodic interrupt goes on while the divider is held in
//! reset, daylight saving time (bit 0 of register B) changes nothing, and
//! SQWE drives no pin.

use std::time::{SystemTime, UNIX_EPOCH};

use serde::Deserialize;

use super::bus::{Device, DeviceAccess};
use crate::*;

/// `[rtc]` in the KMiri config. The ports and the interrupt line are the
/// PC's.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RtcConfigToml {
    /// The clock's time at machine time 0, in seconds since the Unix epoch
    /// (UTC), 0 to `RTC_MAX_BASE`. By default the host's time with isolation
    /// off, else 2000-01-01 00:00:00 UTC.
    #[serde(default)]
    pub base: Option<i64>,
}

/// The latest `base`: 2255-03-14, so that the clock's time in nanoseconds,
/// as QEMU counts it, fits in 63 bits for decades of machine time.
pub const RTC_MAX_BASE: i64 = 9_000_000_000;
/// The clock's time at machine time 0 under isolation without `base`:
/// 2000-01-01 00:00:00 UTC.
const DEFAULT_BASE: i64 = 946_684_800;

/// The index port; the data port follows it.
const PORT_INDEX: u16 = 0x70;
/// The I/O APIC pin of ISA IRQ 8.
pub const RTC_IOAPIC_PIN: u32 = 8;

const NS_PER_SEC: i64 = 1_000_000_000;
const SEC_PER_MIN: i32 = 60;
const MIN_PER_HOUR: i32 = 60;
const HOUR_PER_DAY: i32 = 24;
const SEC_PER_DAY: i32 = 86_400;
/// The frequency of the time base, in Hz.
const RTC_CLOCK_RATE: u64 = 32_768;
/// How long before an update UIP reads as set: 8 cycles of the time base.
const UIP_HOLD_LENGTH: u64 = 8 * NS_PER_SEC as u64 / RTC_CLOCK_RATE;

const RTC_SECONDS: u8 = 0;
const RTC_SECONDS_ALARM: u8 = 1;
const RTC_MINUTES: u8 = 2;
const RTC_MINUTES_ALARM: u8 = 3;
const RTC_HOURS: u8 = 4;
const RTC_HOURS_ALARM: u8 = 5;
const RTC_DAY_OF_WEEK: u8 = 6;
const RTC_DAY_OF_MONTH: u8 = 7;
const RTC_MONTH: u8 = 8;
const RTC_YEAR: u8 = 9;
const RTC_REG_A: u8 = 10;
const RTC_REG_B: u8 = 11;
const RTC_REG_C: u8 = 12;
const RTC_REG_D: u8 = 13;
/// The CMOS byte of the century, which the FADT names.
pub const RTC_CENTURY: u8 = 0x32;
const RTC_IBM_PS2_CENTURY_BYTE: u8 = 0x37;
const REG_EQUIPMENT_BYTE: u8 = 0x14;

const REG_A_UIP: u8 = 0x80;
const REG_B_SET: u8 = 0x80;
const REG_B_PIE: u8 = 0x40;
const REG_B_UIE: u8 = 0x10;
const REG_B_DM: u8 = 0x04;
const REG_B_24H: u8 = 0x02;
const REG_C_IRQF: u8 = 0x80;
const REG_C_PF: u8 = 0x40;
const REG_C_AF: u8 = 0x20;
const REG_C_UF: u8 = 0x10;
const REG_C_MASK: u8 = 0x70;

const KIB: u64 = 1024;
const MIB: u64 = 1024 * KIB;
const GIB: u64 = 1024 * MIB;

/// A broken-down time, as C's `struct tm` (years since 1900, months from 0,
/// days of the week from 0 for Sunday).
#[derive(Default)]
struct Tm {
    sec: i32,
    min: i32,
    hour: i32,
    mday: i32,
    mon: i32,
    year: i32,
    wday: i32,
}

/// Seconds since the Unix epoch at `tm` (QEMU's `mktimegm`).
fn mktimegm(tm: &Tm) -> i64 {
    let (mut y, mut m, d) = (i64::from(tm.year) + 1900, i64::from(tm.mon) + 1, i64::from(tm.mday));
    if m < 3 {
        m += 12;
        y -= 1;
    }
    let days = d + (153 * m - 457) / 5 + 365 * y + y / 4 - y / 100 + y / 400 - 719_469;
    days.wrapping_mul(86_400)
        + 3600 * i64::from(tm.hour)
        + 60 * i64::from(tm.min)
        + i64::from(tm.sec)
}

/// The time `secs` seconds after the Unix epoch (C's `gmtime_r`).
fn gmtime(secs: i64) -> Tm {
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // The civil date of a day count (Howard Hinnant's `civil_from_days`).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let mday = doy - (153 * mp + 2) / 5 + 1;
    let mon = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(mon <= 2);
    Tm {
        sec: (rem % 60) as i32,
        min: (rem / 60 % 60) as i32,
        hour: (rem / 3600) as i32,
        mday: mday as i32,
        mon: (mon - 1) as i32,
        year: (year - 1900) as i32,
        // 1970-01-01 was a Thursday.
        wday: (days + 4).rem_euclid(7) as i32,
    }
}

/// `a * b / c` without overflow (QEMU's `muldiv64`).
fn muldiv64(a: u64, b: u64, c: u64) -> u64 {
    (u128::from(a) * u128::from(b) / u128::from(c)) as u64
}

pub struct Mc146818Rtc {
    cmos_data: [u8; 128],
    cmos_index: u8,
    /// `base` of the config; resolved when the machine starts.
    config_base: Option<i64>,
    started: bool,
    /// The clock's time, in seconds, at machine time `last_update`, less
    /// `offset` nanoseconds.
    base_rtc: i64,
    last_update: u64,
    offset: i64,
    /// The period of the periodic interrupt, in cycles of the time base (0
    /// while it is off), and when it next comes.
    period: u32,
    next_periodic_time: u64,
    periodic_timer: Option<u64>,
    /// When the next update comes, and the alarm after it.
    update_timer: Option<u64>,
    next_alarm_time: u64,
    /// The level of the clock's interrupt line, and how many times it was
    /// raised where it reaches the I/O APIC.
    irq_level: bool,
    asserts: u64,
    /// Whether the HPET's legacy replacement routing has the line.
    irq_disabled: bool,
}

impl Mc146818Rtc {
    pub fn new(config: &RtcConfigToml, total_mem_size: u64, num_cpus: usize, q35: bool) -> Self {
        let mut cmos_data = [0u8; 128];
        cmos_data[usize::from(RTC_REG_A)] = 0x26;
        cmos_data[usize::from(RTC_REG_B)] = REG_B_24H;
        cmos_data[usize::from(RTC_REG_D)] = 0x80;
        let below_4g = total_mem_size.min(4 * GIB);
        let above_4g = total_mem_size - below_4g;
        let mut set = |addr: usize, val: u64, bytes: usize| {
            for i in 0..bytes {
                cmos_data[addr + i] = (val >> (8 * i)) as u8;
            }
        };
        set(0x15, (below_4g / KIB).min(640), 2);
        let extended = (below_4g.saturating_sub(MIB) / KIB).min(65535);
        set(0x17, extended, 2);
        set(0x30, extended, 2);
        set(0x34, (below_4g.saturating_sub(16 * MIB) / (64 * KIB)).min(65535), 2);
        set(0x5b, above_4g / (64 * KIB), 3);
        set(0x5f, if num_cpus > 0xff { 0 } else { num_cpus as u64 - 1 }, 1);
        if q35 {
            // The PC's default boot order "cad" (`set_boot_dev`): disk (2),
            // floppy (1), CD-ROM (3); the floppy boot signature is checked.
            set(0x3d, 0x12, 1);
            set(0x38, 0x30, 1);
            // An FPU and a PS/2 mouse.
            set(usize::from(REG_EQUIPMENT_BYTE), 0x06, 1);
        }
        Mc146818Rtc {
            cmos_data,
            cmos_index: 0,
            config_base: config.base,
            started: false,
            base_rtc: 0,
            last_update: 0,
            offset: 0,
            period: 0,
            next_periodic_time: 0,
            periodic_timer: None,
            update_timer: None,
            next_alarm_time: 0,
            irq_level: false,
            asserts: 0,
            irq_disabled: false,
        }
    }

    fn reg(&self, index: u8) -> u8 {
        self.cmos_data[usize::from(index)]
    }

    fn reg_mut(&mut self, index: u8) -> &mut u8 {
        &mut self.cmos_data[usize::from(index)]
    }

    fn raise_irq(&mut self) {
        self.irq_level = true;
        if !self.irq_disabled {
            self.asserts += 1;
        }
    }

    fn lower_irq(&mut self) {
        self.irq_level = false;
    }

    fn rtc_running(&self) -> bool {
        self.reg(RTC_REG_B) & REG_B_SET == 0 && self.reg(RTC_REG_A) & 0x70 <= 0x20
    }

    fn get_guest_rtc_ns(&self, now: u64) -> i64 {
        self.base_rtc
            .wrapping_mul(NS_PER_SEC)
            .wrapping_add(now.wrapping_sub(self.last_update) as i64)
            .wrapping_add(self.offset)
    }

    fn rtc_periodic_clock_ticks(&self) -> u32 {
        if self.reg(RTC_REG_B) & REG_B_PIE == 0 {
            return 0;
        }
        let mut period_code = u32::from(self.reg(RTC_REG_A) & 0x0f);
        if period_code == 0 {
            return 0;
        }
        if period_code <= 2 {
            period_code += 7;
        }
        1 << (period_code - 1)
    }

    /// QEMU's `periodic_timer_update`, with its default lost tick policy
    /// (discard).
    fn periodic_timer_update(&mut self, current_time: u64, old_period: u32, period_change: bool) {
        let period = self.rtc_periodic_clock_ticks();
        self.period = period;
        if period == 0 {
            self.periodic_timer = None;
            return;
        }
        let cur_clock = muldiv64(current_time, RTC_CLOCK_RATE, NS_PER_SEC as u64);
        let mut lost_clock = 0;
        if old_period != 0 && period_change {
            let next_periodic_clock =
                muldiv64(self.next_periodic_time, RTC_CLOCK_RATE, NS_PER_SEC as u64);
            let last_periodic_clock = next_periodic_clock.saturating_sub(u64::from(old_period));
            lost_clock = cur_clock.saturating_sub(last_periodic_clock);
        }
        lost_clock = lost_clock.min(u64::from(period));
        let next_irq_clock = cur_clock + u64::from(period) - lost_clock;
        self.next_periodic_time = muldiv64(next_irq_clock, NS_PER_SEC as u64, RTC_CLOCK_RATE) + 1;
        self.periodic_timer = Some(self.next_periodic_time);
    }

    /// QEMU's `rtc_periodic_timer`.
    fn rtc_periodic_timer(&mut self) {
        self.periodic_timer_update(self.next_periodic_time, self.period, false);
        *self.reg_mut(RTC_REG_C) |= REG_C_PF;
        if self.reg(RTC_REG_B) & REG_B_PIE != 0 {
            *self.reg_mut(RTC_REG_C) |= REG_C_IRQF;
            self.raise_irq();
        }
    }

    /// QEMU's `check_update_timer`.
    fn check_update_timer(&mut self, now: u64) {
        if self.reg(RTC_REG_A) & 0x60 == 0x60 {
            self.update_timer = None;
            return;
        }
        // QEMU takes the time in nanoseconds as unsigned here.
        let guest_nsec = self.get_guest_rtc_ns(now) as u64 % NS_PER_SEC as u64;
        let mut next_update_time = now + (NS_PER_SEC as u64 - guest_nsec);
        // One second is already accounted for in `next_update_time`.
        let next_alarm_sec = self.get_next_alarm(now);
        self.next_alarm_time = next_update_time
            .wrapping_add(next_alarm_sec.wrapping_sub(1).wrapping_mul(NS_PER_SEC as u64));
        if self.reg(RTC_REG_A) & REG_A_UIP == 0 && self.reg(RTC_REG_C) & REG_C_UF != 0 {
            if self.reg(RTC_REG_B) & REG_B_SET != 0 || self.reg(RTC_REG_C) & REG_C_AF != 0 {
                self.update_timer = None;
                return;
            }
            next_update_time = self.next_alarm_time;
        }
        self.update_timer = Some(next_update_time);
    }

    fn convert_hour(&self, mut hour: i32) -> i32 {
        if self.reg(RTC_REG_B) & REG_B_24H == 0 {
            hour %= 12;
            if self.reg(RTC_HOURS) & 0x80 != 0 {
                hour += 12;
            }
        }
        hour
    }

    /// The seconds from now to the next alarm, 1 to a day (QEMU's
    /// `get_next_alarm`).
    fn get_next_alarm(&mut self, now: u64) -> u64 {
        self.rtc_update_time(now);
        let mut alarm_sec = self.rtc_from_bcd(self.reg(RTC_SECONDS_ALARM));
        let mut alarm_min = self.rtc_from_bcd(self.reg(RTC_MINUTES_ALARM));
        let mut alarm_hour = self.rtc_from_bcd(self.reg(RTC_HOURS_ALARM));
        alarm_hour = if alarm_hour == -1 { -1 } else { self.convert_hour(alarm_hour) };
        let cur_sec = self.rtc_from_bcd(self.reg(RTC_SECONDS));
        let cur_min = self.rtc_from_bcd(self.reg(RTC_MINUTES));
        let cur_hour = self.convert_hour(self.rtc_from_bcd(self.reg(RTC_HOURS)));

        if alarm_hour == -1 {
            alarm_hour = cur_hour;
            if alarm_min == -1 {
                alarm_min = cur_min;
                if alarm_sec == -1 {
                    alarm_sec = cur_sec + 1;
                } else if cur_sec > alarm_sec {
                    alarm_min += 1;
                }
            } else if cur_min == alarm_min {
                if alarm_sec == -1 {
                    alarm_sec = cur_sec + 1;
                } else if cur_sec > alarm_sec {
                    alarm_hour += 1;
                }
                if alarm_sec == SEC_PER_MIN {
                    // Wrap to the next hour: the minutes are not "don't care".
                    alarm_sec = 0;
                    alarm_hour += 1;
                }
            } else if cur_min > alarm_min {
                alarm_hour += 1;
            }
        } else if cur_hour == alarm_hour {
            if alarm_min == -1 {
                alarm_min = cur_min;
                if alarm_sec == -1 {
                    alarm_sec = cur_sec + 1;
                } else if cur_sec > alarm_sec {
                    alarm_min += 1;
                }
                if alarm_sec == SEC_PER_MIN {
                    alarm_sec = 0;
                    alarm_min += 1;
                }
                // Wrap to the next day: the hours are not "don't care".
                alarm_min %= MIN_PER_HOUR;
            } else if cur_min == alarm_min {
                if alarm_sec == -1 {
                    alarm_sec = cur_sec + 1;
                }
                // Wrap to the next day: neither hours nor minutes are
                // "don't care".
                alarm_sec %= SEC_PER_MIN;
            }
        }
        // What is still "don't care" fires at the next minute or second.
        if alarm_min == -1 {
            alarm_min = 0;
        }
        if alarm_sec == -1 {
            alarm_sec = 0;
        }
        if alarm_sec == SEC_PER_MIN {
            alarm_sec = 0;
            alarm_min += 1;
        }
        if alarm_min == MIN_PER_HOUR {
            alarm_min = 0;
            alarm_hour += 1;
        }
        alarm_hour %= HOUR_PER_DAY;

        let hour = alarm_hour - cur_hour;
        let min = hour * MIN_PER_HOUR + alarm_min - cur_min;
        let sec = min * SEC_PER_MIN + alarm_sec - cur_sec;
        // As QEMU's, unsigned: with nonsense in the time bytes, a negative
        // count wraps.
        i64::from(if sec <= 0 { sec + SEC_PER_DAY } else { sec }) as u64
    }

    /// QEMU's `rtc_update_timer`, at time `now`.
    fn rtc_update_timer(&mut self, now: u64) {
        let mut irqs = REG_C_UF;
        // UIP may have been latched: update the time and clear it.
        self.rtc_update_time(now);
        *self.reg_mut(RTC_REG_A) &= !REG_A_UIP;
        if now >= self.next_alarm_time {
            irqs |= REG_C_AF;
        }
        let new_irqs = irqs & !self.reg(RTC_REG_C);
        *self.reg_mut(RTC_REG_C) |= irqs;
        if new_irqs & self.reg(RTC_REG_B) != 0 {
            *self.reg_mut(RTC_REG_C) |= REG_C_IRQF;
            self.raise_irq();
        }
        self.check_update_timer(now);
    }

    fn rtc_to_bcd(&self, a: i32) -> u8 {
        if self.reg(RTC_REG_B) & REG_B_DM != 0 {
            a as u8
        } else {
            (((a / 10) << 4) | (a % 10)) as u8
        }
    }

    fn rtc_from_bcd(&self, a: u8) -> i32 {
        if a & 0xc0 == 0xc0 {
            return -1;
        }
        let a = i32::from(a);
        if self.reg(RTC_REG_B) & REG_B_DM != 0 { a } else { (a >> 4) * 10 + (a & 0x0f) }
    }

    fn rtc_get_time(&self) -> Tm {
        let mut hour = self.rtc_from_bcd(self.reg(RTC_HOURS) & 0x7f);
        if self.reg(RTC_REG_B) & REG_B_24H == 0 {
            hour %= 12;
            if self.reg(RTC_HOURS) & 0x80 != 0 {
                hour += 12;
            }
        }
        // The base year is 0: q35 and microvm give 2000, which QEMU takes
        // as 0 so that the century byte holds the century.
        Tm {
            sec: self.rtc_from_bcd(self.reg(RTC_SECONDS)),
            min: self.rtc_from_bcd(self.reg(RTC_MINUTES)),
            hour,
            wday: self.rtc_from_bcd(self.reg(RTC_DAY_OF_WEEK)) - 1,
            mday: self.rtc_from_bcd(self.reg(RTC_DAY_OF_MONTH)),
            mon: self.rtc_from_bcd(self.reg(RTC_MONTH)) - 1,
            year: self.rtc_from_bcd(self.reg(RTC_YEAR))
                + self.rtc_from_bcd(self.reg(RTC_CENTURY)) * 100
                - 1900,
        }
    }

    /// Sets the clock to the time of the time bytes, at time `now`.
    fn rtc_set_time(&mut self, now: u64) {
        self.base_rtc = mktimegm(&self.rtc_get_time());
        self.last_update = now;
    }

    fn rtc_set_cmos(&mut self, tm: &Tm) {
        *self.reg_mut(RTC_SECONDS) = self.rtc_to_bcd(tm.sec);
        *self.reg_mut(RTC_MINUTES) = self.rtc_to_bcd(tm.min);
        if self.reg(RTC_REG_B) & REG_B_24H != 0 {
            *self.reg_mut(RTC_HOURS) = self.rtc_to_bcd(tm.hour);
        } else {
            let h = if tm.hour % 12 != 0 { tm.hour % 12 } else { 12 };
            *self.reg_mut(RTC_HOURS) = self.rtc_to_bcd(h);
            if tm.hour >= 12 {
                *self.reg_mut(RTC_HOURS) |= 0x80;
            }
        }
        *self.reg_mut(RTC_DAY_OF_WEEK) = self.rtc_to_bcd(tm.wday + 1);
        *self.reg_mut(RTC_DAY_OF_MONTH) = self.rtc_to_bcd(tm.mday);
        *self.reg_mut(RTC_MONTH) = self.rtc_to_bcd(tm.mon + 1);
        let year = tm.year + 1900;
        *self.reg_mut(RTC_YEAR) = self.rtc_to_bcd(year % 100);
        *self.reg_mut(RTC_CENTURY) = self.rtc_to_bcd(year / 100);
    }

    /// Brings the time bytes to the clock's time at `now`, unless SET is set.
    fn rtc_update_time(&mut self, now: u64) {
        let guest_sec = self.get_guest_rtc_ns(now) / NS_PER_SEC;
        if self.reg(RTC_REG_B) & REG_B_SET == 0 {
            self.rtc_set_cmos(&gmtime(guest_sec));
        }
    }

    fn update_in_progress(&mut self, now: u64) -> bool {
        if !self.rtc_running() {
            return false;
        }
        if let Some(next_update_time) = self.update_timer {
            // Latch UIP until the update.
            if now >= next_update_time.saturating_sub(UIP_HOLD_LENGTH) {
                *self.reg_mut(RTC_REG_A) |= REG_A_UIP;
                return true;
            }
        }
        let guest_nsec = self.get_guest_rtc_ns(now);
        guest_nsec % NS_PER_SEC >= NS_PER_SEC - UIP_HOLD_LENGTH as i64
    }

    fn write_data(&mut self, data: u8, now: u64) {
        match self.cmos_index {
            RTC_SECONDS_ALARM | RTC_MINUTES_ALARM | RTC_HOURS_ALARM => {
                *self.reg_mut(self.cmos_index) = data;
                self.check_update_timer(now);
            }
            RTC_IBM_PS2_CENTURY_BYTE
            | RTC_CENTURY
            | RTC_SECONDS
            | RTC_MINUTES
            | RTC_HOURS
            | RTC_DAY_OF_WEEK
            | RTC_DAY_OF_MONTH
            | RTC_MONTH
            | RTC_YEAR => {
                if self.cmos_index == RTC_IBM_PS2_CENTURY_BYTE {
                    self.cmos_index = RTC_CENTURY;
                }
                *self.reg_mut(self.cmos_index) = data;
                // In set mode the time is not updated.
                if self.rtc_running() {
                    self.rtc_set_time(now);
                    self.check_update_timer(now);
                }
            }
            RTC_REG_A => {
                let update_periodic_timer = (self.reg(RTC_REG_A) ^ data) & 0x0f != 0;
                let old_period = self.rtc_periodic_clock_ticks();
                if data & 0x60 == 0x60 {
                    if self.rtc_running() {
                        self.rtc_update_time(now);
                    }
                    *self.reg_mut(RTC_REG_A) &= !REG_A_UIP;
                } else if self.reg(RTC_REG_A) & 0x60 == 0x60 && data & 0x70 <= 0x20 {
                    // When the divider reset ends, the first update comes
                    // half a second later.
                    if self.reg(RTC_REG_B) & REG_B_SET == 0 {
                        self.offset = 500_000_000;
                        self.rtc_set_time(now);
                    }
                    *self.reg_mut(RTC_REG_A) &= !REG_A_UIP;
                }
                // UIP is read-only.
                *self.reg_mut(RTC_REG_A) = (data & !REG_A_UIP) | (self.reg(RTC_REG_A) & REG_A_UIP);
                if update_periodic_timer {
                    self.periodic_timer_update(now, old_period, true);
                }
                self.check_update_timer(now);
            }
            RTC_REG_B => {
                let mut data = data;
                let update_periodic_timer = (self.reg(RTC_REG_B) ^ data) & REG_B_PIE != 0;
                let old_period = self.rtc_periodic_clock_ticks();
                if data & REG_B_SET != 0 {
                    // Bring the time bytes to when the clock stops.
                    if self.rtc_running() {
                        self.rtc_update_time(now);
                    }
                    *self.reg_mut(RTC_REG_A) &= !REG_A_UIP;
                    data &= !REG_B_UIE;
                } else if self.reg(RTC_REG_B) & REG_B_SET != 0 && self.reg(RTC_REG_A) & 0x70 <= 0x20
                {
                    // Leaving set mode sets the clock.
                    self.offset = (self.get_guest_rtc_ns(now) as u64 % NS_PER_SEC as u64) as i64;
                    self.rtc_set_time(now);
                }
                // A flag already set when its interrupt is enabled raises
                // the interrupt at once.
                if data & self.reg(RTC_REG_C) & REG_C_MASK != 0 {
                    *self.reg_mut(RTC_REG_C) |= REG_C_IRQF;
                    self.raise_irq();
                } else {
                    *self.reg_mut(RTC_REG_C) &= !REG_C_IRQF;
                    self.lower_irq();
                }
                *self.reg_mut(RTC_REG_B) = data;
                if update_periodic_timer {
                    self.periodic_timer_update(now, old_period, true);
                }
                self.check_update_timer(now);
            }
            // Read-only.
            RTC_REG_C | RTC_REG_D => {}
            index => *self.reg_mut(index) = data,
        }
    }

    fn read_data(&mut self, now: u64) -> u8 {
        match self.cmos_index {
            RTC_IBM_PS2_CENTURY_BYTE
            | RTC_CENTURY
            | RTC_SECONDS
            | RTC_MINUTES
            | RTC_HOURS
            | RTC_DAY_OF_WEEK
            | RTC_DAY_OF_MONTH
            | RTC_MONTH
            | RTC_YEAR => {
                if self.cmos_index == RTC_IBM_PS2_CENTURY_BYTE {
                    self.cmos_index = RTC_CENTURY;
                }
                if self.rtc_running() {
                    self.rtc_update_time(now);
                }
                self.reg(self.cmos_index)
            }
            RTC_REG_A => {
                let ret = self.reg(RTC_REG_A);
                if self.update_in_progress(now) { ret | REG_A_UIP } else { ret }
            }
            RTC_REG_C => {
                let ret = self.reg(RTC_REG_C);
                self.lower_irq();
                *self.reg_mut(RTC_REG_C) = 0;
                if ret & (REG_C_UF | REG_C_AF) != 0 {
                    self.check_update_timer(now);
                }
                ret
            }
            index => self.reg(index),
        }
    }

    /// Starts the clock at machine time 0 (QEMU's `rtc_set_date_from_host`
    /// and `check_update_timer` when the device is realized).
    fn start<'tcx>(&mut self, this: &MiriInterpCx<'tcx>) {
        self.started = true;
        self.base_rtc = self.config_base.unwrap_or_else(|| {
            if this.machine.communicate() {
                SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs() as i64)
            } else {
                DEFAULT_BASE
            }
        });
        self.last_update = 0;
        self.offset = 0;
        self.rtc_set_cmos(&gmtime(self.base_rtc));
        self.check_update_timer(0);
    }
}

impl Device for Mc146818Rtc {
    fn window(&self) -> (u64, u64) {
        (0, 0)
    }

    fn port_ranges(&self) -> Vec<(u16, u16)> {
        vec![(PORT_INDEX, 2)]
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
                "RTC: a {size}-byte access at port {port:#x}; its registers are one byte at ports 0x70 and 0x71"
            );
        }
        let now = this.machine.time_now();
        let read = match (port, value) {
            (PORT_INDEX, None) => 0xff,
            (PORT_INDEX, Some(val)) => {
                self.cmos_index = val as u8 & 0x7f;
                0
            }
            (_, None) => self.read_data(now),
            (_, Some(val)) => {
                self.write_data(val as u8, now);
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
        unreachable!("the RTC has no register window")
    }

    fn irq_line(&self) -> Option<u32> {
        Some(RTC_IOAPIC_PIN)
    }

    fn irq_asserts(&self) -> u64 {
        self.asserts
    }

    fn next_event(&self) -> Option<u64> {
        if !self.started {
            return Some(0);
        }
        [self.periodic_timer, self.update_timer].into_iter().flatten().min()
    }

    fn advance<'tcx>(&mut self, this: &mut MiriInterpCx<'tcx>, now: u64) -> InterpResult<'tcx> {
        if !self.started {
            self.start(this);
        }
        // The HPET's legacy replacement routing takes the line, and gives it
        // back at its level (QEMU's `hpet_handle_legacy_irq` and the
        // routing's end in `hpet_ram_write`).
        let hpet_legacy = this.machine.hpet_legacy;
        if hpet_legacy != self.irq_disabled {
            self.irq_disabled = hpet_legacy;
            if !hpet_legacy && self.irq_level {
                self.asserts += 1;
            }
        }
        // The timers that are due, in the order of their times.
        loop {
            let periodic = self.periodic_timer.filter(|&time| time <= now);
            let update = self.update_timer.filter(|&time| time <= now);
            match (periodic, update) {
                (Some(p), Some(u)) if p <= u => self.rtc_periodic_timer(),
                (Some(_), None) => self.rtc_periodic_timer(),
                (_, Some(u)) => self.rtc_update_timer(u),
                (None, None) => break,
            }
        }
        interp_ok(())
    }
}
