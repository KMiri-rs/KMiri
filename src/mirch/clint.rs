//! A core-local interruptor (CLINT, the SiFive layout that QEMU's `virt`
//! machine also uses) at the address that `[clint]` in the KMiri config gives,
//! on the device bus (`bus.rs`).
//!
//! It has one machine timer for all CPUs and, for each CPU `h`, a software
//! interrupt bit and a timer compare register:
//!
//! - `msip[h]` (4 bytes at `base + 4 * h`): bit 0 is the CPU's software
//!   interrupt, pending while it is 1.
//! - `mtimecmp[h]` (8 bytes at `base + 0x4000 + 8 * h`): the CPU's timer
//!   interrupt is pending while `mtime >= mtimecmp[h]`.
//! - `mtime` (8 bytes at `base + 0xbff8`).
//!
//! `mtimecmp[h]` and `mtime` can also be accessed as two 4-byte halves, the
//! low one first, as 32-bit software does (and some 64-bit software too).
//!
//! Both interrupts are levels, as on hardware: a handler that does not clear
//! the condition (write `msip` back to 0, or move `mtimecmp` past `mtime`) is
//! entered again as soon as it returns. The software interrupt is delivered as
//! vector 3 and the timer interrupt as vector 7, their RISC-V `mcause` codes;
//! the software interrupt goes first when both are pending, and both go before
//! the PLIC's external interrupt, as on QEMU (`MiriMachine::pending_level`).
//!
//! `mtime` is the machine's virtual time (`clock.rs`), which advances by one
//! every `basic_blocks_per_tick` basic blocks that any CPU executes. When every
//! CPU waits for an interrupt, time jumps to the earliest `mtimecmp` of a
//! waiting CPU or the earliest time a device changes by itself (input arriving
//! at the UART, `uart16550.rs`), whichever comes first; if there is neither,
//! nothing can wake them and the program is reported as halted. The injection
//! counters of `[irq]` make a CPU's timer expire early: time jumps to its
//! `mtimecmp`, unless that is all ones (no deadline) or the timer interrupt is
//! masked (`MiriMachine::local_timer`). `mtimecmp` starts at
//! 0, as on QEMU (the specification leaves the reset value unspecified): the
//! timer interrupt of every CPU is pending from the start, until the program
//! moves its `mtimecmp` past `mtime` (`dev/qemu-reference/riscv-clint` and
//! `riscv-interrupts`, `tests/pass/kmiri/qemu-ref-riscv-clint.rs`).
//!
//! Each kind can be masked on its own (`kern_miri_irq_source_set_enabled`, the
//! counterpart of a bit of the `mie` register); both start unmasked, so once
//! interrupts are on (`kern_miri_irq_enable`) both kinds are taken. Writing
//! `msip` is not a synchronization: the CPU that takes the interrupt sees the
//! writer's earlier stores only through the program's own synchronization.

use serde::Deserialize;

use super::bus::{Device, DeviceAccess};
use crate::*;

/// `[clint]` in the KMiri config.
#[derive(Clone, Debug, Deserialize)]
pub struct ClintConfigToml {
    /// Physical address of `msip[0]`.
    pub base_addr: u64,
    /// Basic blocks per `mtime` tick: the rate of the machine's time
    /// (`clock.rs`).
    #[serde(default = "default_basic_blocks_per_tick")]
    pub basic_blocks_per_tick: u64,
    /// `mtime` ticks per second, as the device tree's `timebase-frequency`
    /// tells the kernel: 10 MHz on QEMU's `virt`. Spans of real time in the
    /// KMiri config go by it (`clock.rs`).
    #[serde(default = "default_timebase_frequency")]
    pub timebase_frequency: u64,
}

fn default_basic_blocks_per_tick() -> u64 {
    1
}

fn default_timebase_frequency() -> u64 {
    10_000_000
}

/// The size of the register window.
pub const CLINT_WINDOW: u64 = 0xc000;
const MTIMECMP: u64 = 0x4000;
const MTIME: u64 = 0xbff8;
/// RISC-V `mcause` code of the machine software interrupt.
pub const CLINT_SOFTWARE_VECTOR: u8 = 3;
/// RISC-V `mcause` code of the machine timer interrupt.
pub const CLINT_TIMER_VECTOR: u8 = 7;

enum Register {
    Msip(usize),
    Mtimecmp(usize),
    Mtime,
    /// The low (`false`) or high (`true`) 4 bytes of `mtimecmp`.
    MtimecmpHalf(usize, bool),
    /// The low (`false`) or high (`true`) 4 bytes of `mtime`.
    MtimeHalf(bool),
}

/// The half of `value` that `high` selects.
fn half(value: u64, high: bool) -> u64 {
    if high { value >> 32 } else { value & 0xffff_ffff }
}

/// `value` with the half that `high` selects replaced by `new`.
fn with_half(value: u64, high: bool, new: u64) -> u64 {
    if high { (value & 0xffff_ffff) | (new << 32) } else { (value & !0xffff_ffff) | new }
}

pub struct Clint {
    base_addr: u64,
    msip: Vec<bool>,
    mtimecmp: Vec<u64>,
}

impl Clint {
    pub fn new(config: &ClintConfigToml, num_cpus: usize) -> Self {
        Self {
            base_addr: config.base_addr,
            msip: vec![false; num_cpus],
            mtimecmp: vec![0; num_cpus],
        }
    }

    /// Whether the interrupt of CPU `cpu` with vector `vector` is raised at
    /// time `mtime`.
    pub fn vector_raised(&self, cpu: usize, vector: u8, mtime: u64) -> bool {
        match vector {
            CLINT_SOFTWARE_VECTOR => self.msip[cpu],
            CLINT_TIMER_VECTOR => mtime >= self.mtimecmp[cpu],
            _ => false,
        }
    }

    /// The timer compare value of CPU `cpu`.
    pub fn mtimecmp(&self, cpu: usize) -> u64 {
        self.mtimecmp[cpu]
    }

    /// The register at `addr` if an access of `size` bytes there lies in the
    /// window. An access that overlaps the window without being exactly one
    /// register is reported.
    fn register<'tcx>(&self, addr: u64, size: u64) -> InterpResult<'tcx, Option<Register>> {
        let end = addr.saturating_add(size);
        if end <= self.base_addr || addr >= self.base_addr + CLINT_WINDOW {
            return interp_ok(None);
        }
        let offset = addr.wrapping_sub(self.base_addr);
        let num_cpus = self.msip.len() as u64;
        let register = if addr < self.base_addr {
            None
        } else if offset < MTIMECMP {
            (size == 4 && offset.is_multiple_of(4) && offset / 4 < num_cpus)
                .then(|| Register::Msip((offset / 4) as usize))
        } else if offset >= MTIME {
            match (offset - MTIME, size) {
                (0, 8) => Some(Register::Mtime),
                (0, 4) => Some(Register::MtimeHalf(false)),
                (4, 4) => Some(Register::MtimeHalf(true)),
                _ => None,
            }
        } else {
            let index = (offset - MTIMECMP) / 8;
            let cpu = index as usize;
            match ((offset - MTIMECMP) % 8, size) {
                _ if index >= num_cpus => None,
                (0, 8) => Some(Register::Mtimecmp(cpu)),
                (0, 4) => Some(Register::MtimecmpHalf(cpu, false)),
                (4, 4) => Some(Register::MtimecmpHalf(cpu, true)),
                _ => None,
            }
        };
        let Some(register) = register else {
            throw_unsup_format!(
                "CLINT at {:#x}: a {size}-byte access at {addr:#x} is not one of its registers \
                 (4-byte `msip`; `mtimecmp` and `mtime` as 8 bytes or as 4-byte halves; for {num_cpus} CPUs)",
                self.base_addr
            );
        };
        interp_ok(Some(register))
    }
}

impl Device for Clint {
    fn window(&self) -> (u64, u64) {
        (self.base_addr, CLINT_WINDOW)
    }

    fn access<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        access: &DeviceAccess<'tcx>,
        value: Option<u64>,
    ) -> InterpResult<'tcx, u64> {
        let addr = access.paddr;
        let register = self.register(addr, access.size)?.unwrap();
        if let Some(ty) = access.ty
            && !ty.is_integral()
        {
            throw_unsup_format!(
                "CLINT at {:#x}: a volatile access of type `{ty}` at {addr:#x}; only integer accesses are modelled",
                self.base_addr
            );
        }
        let blocks = this.machine.basic_block_count;
        let mtime = this.machine.time_now();
        let Some(value) = value else {
            return interp_ok(match register {
                Register::Msip(cpu) => u64::from(self.msip[cpu]),
                Register::Mtimecmp(cpu) => self.mtimecmp[cpu],
                Register::Mtime => mtime,
                Register::MtimecmpHalf(cpu, high) => half(self.mtimecmp[cpu], high),
                Register::MtimeHalf(high) => half(mtime, high),
            });
        };
        let woken = match register {
            Register::Msip(cpu) => {
                self.msip[cpu] = value & 1 != 0;
                self.msip[cpu].then_some(cpu)
            }
            Register::Mtimecmp(cpu) => {
                self.mtimecmp[cpu] = value;
                None
            }
            Register::Mtime => {
                this.machine.clock.set(value, blocks);
                None
            }
            Register::MtimecmpHalf(cpu, high) => {
                self.mtimecmp[cpu] = with_half(self.mtimecmp[cpu], high, value);
                None
            }
            Register::MtimeHalf(high) => {
                this.machine.clock.set(with_half(mtime, high, value), blocks);
                None
            }
        };
        if let Some(cpu) = woken {
            this.machine.threads.set_cpu_halted(cpu, false);
        }
        interp_ok(0)
    }
}
