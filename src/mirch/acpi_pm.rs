//! The ACPI fixed hardware of KMiri's x86 machine when its ACPI tables are
//! not hardware-reduced (`[acpi] hardware_reduced = false`, `acpi.rs`): the
//! power management registers of the ICH9 LPC bridge of QEMU's `q35` machine
//! (`hw/acpi/ich9.c`, `hw/acpi/core.c`) at I/O ports 0x600 to 0x67f, where
//! SeaBIOS puts them, the APM ports 0xb2 and 0xb3 (`hw/isa/apm.c`), and the
//! bridge's reset control register at 0xcf9, as QEMU 10.2.1 has them:
//!
//! - PM1 status (0x600) and enable (0x602), 16 bits each. Writing 1 to a
//!   status bit clears it. The timer status bit (TMR_STS) is set each time
//!   bit 23 of the PM timer changes, as QEMU computes it: it is set at reset,
//!   and clearing it moves the time it is next set to the next multiple of
//!   2^23 timer ticks. No other status bit is ever set: KMiri has no power
//!   button press, RTC alarm or global lock release. Enabling the timer's
//!   interrupt (TMR_EN), which QEMU raises as an SCI on ISA IRQ 9 while
//!   TMR_STS is set, is reported as unsupported; the other enable bits are
//!   kept, as their status bits stay clear.
//! - PM1 control (0x604), 16 bits. A write keeps the value without SLP_EN.
//!   With SLP_EN, the sleep type of the DSDT's `\_S5` (0) or `\_S4` (2) shuts
//!   the machine down, which ends the run with exit code 0 as QEMU exits after
//!   a guest shutdown (for S4, after it reports a suspend to disk); the sleep
//!   type of `\_S3` (1, suspend to RAM) is reported as unsupported, as KMiri
//!   cannot suspend and wake the machine; other types do nothing.
//! - The PM timer (0x608), 32 bits, read-only: the machine time (`clock.rs`,
//!   in nanoseconds) counted at 3.579545 MHz, in 24 bits. Writes are ignored.
//! - GPE0 (0x620 to 0x62f), 8 status bytes, then 8 enable bytes, read and
//!   written 1, 2 or 4 bytes at a time. No device of KMiri raises a
//!   general-purpose event (on QEMU: hotplug), so the status bytes read 0;
//!   the enable bytes are kept.
//! - APM control (0xb2, the FADT's SMI command port) and status (0xb3), one
//!   byte each, which read what was last written. Writing the FADT's ACPI
//!   enable value (2) to 0xb2 sets the SCI_EN bit of PM1 control, and the
//!   disable value (3) clears it. Any other value raises an SMI, which SeaBIOS
//!   has enabled, and is reported as unsupported: KMiri models no SMM.
//! - Reset control (0xcf9, the FADT's reset register, `hw/isa/lpc_ich9.c`),
//!   one byte, which keeps the bits FULL_RST (3) and SYS_RST (1) of what is
//!   written. A write with RST_CPU (bit 2), as of the FADT's reset value 0xf,
//!   resets the machine, which is reported as unsupported: KMiri cannot
//!   restart the machine.
//!
//! The registers start as QEMU resets them: everything 0. SeaBIOS sets only
//! the bridge's PM base and ACPI enable, which are where they have to be for
//! the registers to be at these ports, and the SMI enable register. Reported
//! as unsupported: an access of another size than these (QEMU widens a 1-byte
//! access of a 16-bit register, for one), and an access to the rest of the
//! 128 bytes at 0x600, among them the SMI and TCO registers.

use super::bus::{Device, DeviceAccess};
use crate::*;

/// The SCI: ISA IRQ 9 (QEMU's `ICH9_LPC_SCI_IRQ` default).
pub const ACPI_PM_SCI_IRQ: u8 = 9;
/// The SMI command port, the APM control port (QEMU's `ACPI_PORT_SMI_CMD`).
pub const ACPI_PM_SMI_CMD: u16 = 0xb2;
/// The values written to the SMI command port to enable and disable ACPI
/// (QEMU's `ICH9_APM_ACPI_ENABLE` and `ICH9_APM_ACPI_DISABLE`).
pub const ACPI_PM_ACPI_ENABLE: u8 = 2;
pub const ACPI_PM_ACPI_DISABLE: u8 = 3;
/// The PM1a event block, the PM1a control block, the PM timer and GPE0 (PM
/// base 0x600, as SeaBIOS sets it, and QEMU's `ICH9_PMIO_*` offsets), and
/// the length of GPE0 (`ICH9_PMIO_GPE0_LEN`).
pub const ACPI_PM_PM1A_EVT: u16 = PM_BASE;
pub const ACPI_PM_PM1A_CNT: u16 = PM_BASE + 0x04;
pub const ACPI_PM_TMR: u16 = PM_BASE + 0x08;
pub const ACPI_PM_GPE0_BLK: u16 = PM_BASE + 0x20;
pub const ACPI_PM_GPE0_LEN: u8 = 16;
/// The reset control register and the value that the FADT gives to write to
/// it to reset the machine (QEMU's `ICH9_RST_CNT_IOPORT` and `reset_val`).
pub const ACPI_PM_RESET_REG: u16 = 0xcf9;
pub const ACPI_PM_RESET_VALUE: u8 = 0xf;
/// The sleep types of S3, S4 and S5 that the DSDT gives (QEMU's `s4_val`
/// default for S4).
pub const ACPI_PM_SLP_TYP_S3: u8 = 1;
pub const ACPI_PM_SLP_TYP_S4: u8 = 2;
pub const ACPI_PM_SLP_TYP_S5: u8 = 0;

const PM_BASE: u16 = 0x600;
/// The size of the power management I/O block (`ICH9_PMIO_SIZE`).
const PM_SIZE: u16 = 128;
const PM1_STS: u16 = PM_BASE;
const PM1_EN: u16 = PM_BASE + 0x02;
const APM_STS: u16 = ACPI_PM_SMI_CMD + 1;

const TMR_STS: u16 = 1 << 0;
const TMR_EN: u16 = 1 << 0;
const SCI_EN: u16 = 1 << 0;
const SLP_TYP_POS: u32 = 10;
const SLP_TYP_MASK: u16 = 0x7;
const SLP_EN: u16 = 1 << 13;
/// Reset control: SYS_RST, RST_CPU, FULL_RST.
const RST_CPU: u8 = 1 << 2;
const RST_CNT_KEPT: u8 = 1 << 1 | 1 << 3;

/// The PM timer's frequency (`PM_TIMER_FREQUENCY`).
const PM_TIMER_FREQ: u128 = 3_579_545;
const NS_PER_SEC: u128 = 1_000_000_000;
const PM_TIMER_MASK: u64 = 0xff_ffff;

pub struct AcpiPm {
    pm1_sts: u16,
    pm1_en: u16,
    pm1_cnt: u16,
    /// The timer tick at whose time TMR_STS is next set (QEMU's
    /// `overflow_time`).
    tmr_overflow: u64,
    gpe0_en: [u8; ACPI_PM_GPE0_LEN as usize / 2],
    apm_cnt: u8,
    apm_sts: u8,
    rst_cnt: u8,
}

impl AcpiPm {
    pub fn new() -> Self {
        Self {
            pm1_sts: 0,
            pm1_en: 0,
            pm1_cnt: 0,
            tmr_overflow: 0,
            gpe0_en: [0; ACPI_PM_GPE0_LEN as usize / 2],
            apm_cnt: 0,
            apm_sts: 0,
            rst_cnt: 0,
        }
    }

    /// The PM timer ticks counted by time `now`, in full.
    fn ticks(now: u64) -> u64 {
        (u128::from(now) * PM_TIMER_FREQ / NS_PER_SEC) as u64
    }

    /// PM1 status at time `now` (QEMU's `acpi_pm1_evt_get_sts`).
    fn pm1_sts(&mut self, now: u64) -> u16 {
        if now >= (u128::from(self.tmr_overflow) * NS_PER_SEC / PM_TIMER_FREQ) as u64 {
            self.pm1_sts |= TMR_STS;
        }
        self.pm1_sts
    }

    /// A write of `val` to PM1 status at time `now` (`acpi_pm1_evt_write_sts`).
    fn write_pm1_sts(&mut self, val: u16, now: u64) {
        if self.pm1_sts(now) & val & TMR_STS != 0 {
            self.tmr_overflow = (Self::ticks(now) + 0x80_0000) & !0x7f_ffff;
        }
        self.pm1_sts &= !val;
    }

    /// A write of `val` to PM1 control (`acpi_pm1_cnt_write`).
    fn write_pm1_cnt<'tcx>(&mut self, val: u16) -> InterpResult<'tcx> {
        self.pm1_cnt = val & !SLP_EN;
        if val & SLP_EN == 0 {
            return interp_ok(());
        }
        let state = match ((val >> SLP_TYP_POS) & SLP_TYP_MASK) as u8 {
            ACPI_PM_SLP_TYP_S5 => "S5",
            ACPI_PM_SLP_TYP_S4 => "S4",
            ACPI_PM_SLP_TYP_S3 =>
                throw_unsup_format!(
                    "ACPI: a suspend to RAM (S3) through PM1 control; KMiri cannot suspend the machine"
                ),
            _ => return interp_ok(()),
        };
        eprintln!("[kmiri] ACPI shutdown ({state})");
        throw_machine_stop!(TerminationInfo::Exit { exit_code: 0, leak_check: false })
    }

    /// A write of `val` to the APM control port (`apm_ioport_writeb`,
    /// `ich9_apm_ctrl_changed`).
    fn write_apm_cnt<'tcx>(&mut self, val: u8) -> InterpResult<'tcx> {
        self.apm_cnt = val;
        match val {
            ACPI_PM_ACPI_ENABLE => self.pm1_cnt |= SCI_EN,
            ACPI_PM_ACPI_DISABLE => self.pm1_cnt &= !SCI_EN,
            _ =>
                throw_unsup_format!(
                    "APM: {val:#x} written to the APM control port {ACPI_PM_SMI_CMD:#x} raises an SMI; KMiri models no SMM"
                ),
        }
        interp_ok(())
    }
}

impl Device for AcpiPm {
    fn window(&self) -> (u64, u64) {
        (0, 0)
    }

    fn port_ranges(&self) -> Vec<(u16, u16)> {
        vec![(PM_BASE, PM_SIZE), (ACPI_PM_SMI_CMD, 2), (ACPI_PM_RESET_REG, 1)]
    }

    fn port_access<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        port: u16,
        size: u64,
        value: Option<u32>,
    ) -> InterpResult<'tcx, u32> {
        let gpe0 = ACPI_PM_GPE0_BLK..ACPI_PM_GPE0_BLK + u16::from(ACPI_PM_GPE0_LEN);
        let read = match (port, size, value) {
            (ACPI_PM_SMI_CMD, 1, None) => self.apm_cnt.into(),
            (ACPI_PM_SMI_CMD, 1, Some(val)) => {
                self.write_apm_cnt(val as u8)?;
                0
            }
            (APM_STS, 1, None) => self.apm_sts.into(),
            (APM_STS, 1, Some(val)) => {
                self.apm_sts = val as u8;
                0
            }
            (ACPI_PM_RESET_REG, 1, None) => self.rst_cnt.into(),
            (ACPI_PM_RESET_REG, 1, Some(val)) => {
                if val as u8 & RST_CPU != 0 {
                    throw_unsup_format!(
                        "ACPI: a reset through the reset control register; KMiri cannot restart the machine"
                    );
                }
                self.rst_cnt = val as u8 & RST_CNT_KEPT;
                0
            }
            (PM1_STS, 2, None) => self.pm1_sts(this.machine.time_now()).into(),
            (PM1_STS, 2, Some(val)) => {
                self.write_pm1_sts(val as u16, this.machine.time_now());
                0
            }
            (PM1_EN, 2, None) => self.pm1_en.into(),
            (PM1_EN, 2, Some(val)) => {
                if val as u16 & TMR_EN != 0 {
                    throw_unsup_format!(
                        "ACPI: TMR_EN set in PM1 enable; the PM timer's interrupt (an SCI on ISA IRQ {ACPI_PM_SCI_IRQ}) is not modelled"
                    );
                }
                self.pm1_en = val as u16;
                0
            }
            (ACPI_PM_PM1A_CNT, 2, None) => self.pm1_cnt.into(),
            (ACPI_PM_PM1A_CNT, 2, Some(val)) => {
                self.write_pm1_cnt(val as u16)?;
                0
            }
            (ACPI_PM_TMR, 4, None) => (Self::ticks(this.machine.time_now()) & PM_TIMER_MASK) as u32,
            (ACPI_PM_TMR, 4, Some(_)) => 0,
            (_, 1 | 2 | 4, _) if gpe0.contains(&port) && port + size as u16 <= gpe0.end => {
                // Byte by byte, as QEMU's `ich9_gpe_ops` take them: the status
                // bytes read 0, the enable bytes are kept.
                let mut read = 0;
                for i in 0..size as u16 {
                    let Some(en) =
                        (port + i - gpe0.start).checked_sub(u16::from(ACPI_PM_GPE0_LEN) / 2)
                    else {
                        continue;
                    };
                    let en = &mut self.gpe0_en[usize::from(en)];
                    match value {
                        None => read |= u32::from(*en) << (8 * i),
                        Some(val) => *en = (val >> (8 * i)) as u8,
                    }
                }
                read
            }
            _ =>
                throw_unsup_format!(
                    "ACPI power management: a {size}-byte access at port {port:#x}; only PM1 status, enable and control (2 bytes at 0x600, 0x602, 0x604), the PM timer (4 bytes at 0x608), GPE0 (0x620 to 0x62f) the APM ports (1 byte at 0xb2, 0xb3) and the reset control register (1 byte at 0xcf9) are modelled"
                ),
        };
        interp_ok(read)
    }

    fn access<'tcx>(
        &mut self,
        _this: &mut MiriInterpCx<'tcx>,
        _access: &DeviceAccess<'tcx>,
        _value: Option<u64>,
    ) -> InterpResult<'tcx, u64> {
        unreachable!("the ACPI power management registers have no register window")
    }
}
