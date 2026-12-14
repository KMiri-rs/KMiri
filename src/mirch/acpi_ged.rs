//! The registers of the ACPI Generic Event Device of KMiri's x86 machine,
//! which is there whenever its ACPI tables are hardware-reduced (`[acpi]`,
//! by default, `acpi.rs`).
//!
//! As on QEMU's `microvm` (`hw/acpi/generic_event_device.c`,
//! `hw/i386/microvm.h`), three byte registers at `0xfea0_0200`: the sleep
//! control register (offset 0), the sleep status register (1) and the reset
//! register (2). The FADT points to the first two, which is how a
//! hardware-reduced ACPI machine is turned off (ACPI 6.0, section 4.8.3.7): a
//! kernel writes the S5 sleep type of the DSDT's `\_S5` object (5) with
//! `SLP_EN` to the sleep control register, and the machine shuts down, which
//! ends the run with exit code 0 as QEMU exits after a guest shutdown. Every
//! register reads 0, and other writes are ignored. A write of the reset value
//! to the reset register is reported as unsupported: KMiri cannot restart the
//! machine, and its FADT, unlike microvm's, does not offer the register.
//!
//! Not modelled: the event selector of the device, its interrupt and the
//! events it reports (CPU and memory hotplug, the power button).

use super::bus::{Device, DeviceAccess};
use crate::*;

/// The physical address of the registers (QEMU's `GED_MMIO_BASE_REGS`).
pub const ACPI_GED_REGS_BASE: u64 = 0xfea0_0200;
/// The offset of the sleep control register (`ACPI_GED_REG_SLEEP_CTL`).
pub const ACPI_GED_SLEEP_CTL: u64 = 0;
/// The offset of the sleep status register (`ACPI_GED_REG_SLEEP_STS`).
pub const ACPI_GED_SLEEP_STS: u64 = 1;
/// The sleep type of S5, soft off (`ACPI_GED_SLP_TYP_S5`).
pub const ACPI_GED_SLP_TYP_S5: u8 = 5;

const REG_RESET: u64 = 2;
const REG_COUNT: u64 = 3;
const SLP_TYP_POS: u32 = 2;
const SLP_TYP_MASK: u64 = 0x7;
const SLP_EN: u64 = 0x20;
const RESET_VALUE: u64 = 0x42;

pub struct AcpiGed;

impl Device for AcpiGed {
    fn window(&self) -> (u64, u64) {
        (ACPI_GED_REGS_BASE, REG_COUNT)
    }

    fn access<'tcx>(
        &mut self,
        _this: &mut MiriInterpCx<'tcx>,
        access: &DeviceAccess<'tcx>,
        value: Option<u64>,
    ) -> InterpResult<'tcx, u64> {
        let (addr, size) = (access.paddr, access.size);
        if addr < ACPI_GED_REGS_BASE
            || access.end() > ACPI_GED_REGS_BASE + REG_COUNT
            || size != 1
            || access.ty.is_some_and(|ty| !ty.is_integral())
        {
            let ty = access.ty.map_or_else(|| format!("u{}", 8 * size), |ty| ty.to_string());
            throw_unsup_format!(
                "ACPI GED registers: a {size}-byte access of type `{ty}` at {addr:#x}; only 1-byte integer accesses are modelled"
            );
        }
        let Some(data) = value else { return interp_ok(0) };
        match addr - ACPI_GED_REGS_BASE {
            ACPI_GED_SLEEP_CTL => {
                let slp_typ = (data >> SLP_TYP_POS) & SLP_TYP_MASK;
                if data & SLP_EN != 0 && slp_typ == u64::from(ACPI_GED_SLP_TYP_S5) {
                    eprintln!("[kmiri] ACPI shutdown (S5)");
                    throw_machine_stop!(TerminationInfo::Exit { exit_code: 0, leak_check: false });
                }
            }
            REG_RESET if data == RESET_VALUE =>
                throw_unsup_format!("ACPI GED: a reset through the reset register; KMiri cannot restart the machine"),
            _ => {}
        }
        interp_ok(0)
    }
}
