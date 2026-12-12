//! A platform-level interrupt controller (PLIC, the SiFive layout that QEMU's
//! `virt` machine also uses) at the address that `[plic]` in the KMiri config
//! gives, on the device bus (`bus.rs`).
//!
//! The PLIC collects the interrupt lines of devices ("sources", numbered from
//! 1) and drives the external interrupt of CPU 0. Only that one target
//! (context 0, machine mode of hart 0) is modelled. Its registers, all 4 bytes
//! wide:
//!
//! - `priority[s]` (at `base + 4 * s`): priority of source `s`, 0 to 7; a
//!   source with priority 0 never interrupts.
//! - `pending` (bit `s % 32` of the word at `base + 0x1000 + 4 * (s / 32)`,
//!   read-only): a device has asserted source `s` and no claim has taken it
//!   since.
//! - `enable` (the same layout at `base + 0x2000`): source `s` may interrupt
//!   the target.
//! - `threshold` (at `base + 0x20_0000`): only sources with a priority above
//!   it interrupt the target.
//! - `claim/complete` (at `base + 0x20_0004`): a read returns the pending
//!   enabled source that is not claimed and has the highest priority above
//!   the threshold (the lowest number among equals), or 0, and claims it: the
//!   source is not pending any more. Writing a source's number completes it.
//!
//! This is QEMU's PLIC (`hw/intc/sifive_plic.c`), checked against it
//! (`dev/qemu-reference/riscv-plic`, `tests/pass/kmiri/qemu-ref-riscv-plic.rs`).
//! A source becomes pending each time its device asserts its interrupt line:
//! drives it high, whether or not it already was (`Device::irq_asserts`). It
//! stays pending until it is claimed, also when the device lets the line fall
//! before that, and it can become pending again while it is claimed; the PLIC
//! forwards it only once it is completed. After a completion the source is
//! not pending just because the line is still high, as it would be behind the
//! gateway that the PLIC specification describes: it is pending again when
//! the device asserts the line again, which QEMU's devices do whenever they
//! work out their line anew. A handler that serves its device before it
//! completes the source does not see the difference.
//!
//! The external interrupt is a level: it is raised while a read of `claim`
//! would return a source. It is delivered as vector 11, its RISC-V `mcause`
//! code.
//!
//! The devices with an interrupt line are the 16550 UART (`uart16550.rs`) and
//! the virtio MMIO transport (`virtio_mmio.rs`).

use rustc_data_structures::fx::FxHashMap;
use serde::Deserialize;

use super::bus::{Device, DeviceAccess};
use crate::*;

/// `[plic]` in the KMiri config.
#[derive(Clone, Debug, Deserialize)]
pub struct PlicConfigToml {
    /// Physical address of the register window.
    pub base_addr: u64,
    /// Sources `1..=num_sources` exist.
    #[serde(default = "default_num_sources")]
    pub num_sources: u32,
}

fn default_num_sources() -> u32 {
    95
}

/// The size of the register window.
pub const PLIC_WINDOW: u64 = 0x400_0000;
/// One more than the largest source number the register layout has room for.
pub const PLIC_MAX_SOURCES: u32 = 1024;
/// RISC-V `mcause` code of the machine external interrupt.
pub const PLIC_EXTERNAL_VECTOR: u8 = 11;

const PRIORITY_END: u64 = 0x1000;
const PENDING: u64 = 0x1000;
const PENDING_END: u64 = 0x1080;
const ENABLE: u64 = 0x2000;
const ENABLE_END: u64 = 0x2080;
const THRESHOLD: u64 = 0x20_0000;
const CLAIM: u64 = 0x20_0004;
const PRIORITY_MASK: u32 = 7;

enum Register {
    Priority(usize),
    Pending(usize),
    Enable(usize),
    Threshold,
    Claim,
}

pub struct Plic {
    base_addr: u64,
    num_sources: u32,
    priority: Vec<u32>,
    enable: Vec<u32>,
    threshold: u32,
    /// The sources that a device has asserted and no claim has taken since.
    pending: Vec<bool>,
    claimed: Vec<bool>,
    /// The assertions of each line of each device (by its index and the
    /// line) that `take_assertions` has seen.
    seen_asserts: FxHashMap<(usize, u32), u64>,
}

impl Plic {
    pub fn new(config: &PlicConfigToml) -> Self {
        Self {
            base_addr: config.base_addr,
            num_sources: config.num_sources,
            priority: vec![0; PLIC_MAX_SOURCES as usize],
            enable: vec![0; (PLIC_MAX_SOURCES / 32) as usize],
            threshold: 0,
            pending: vec![false; PLIC_MAX_SOURCES as usize],
            claimed: vec![false; PLIC_MAX_SOURCES as usize],
            seen_asserts: FxHashMap::default(),
        }
    }

    /// The sources that the devices have asserted since `take_assertions`
    /// last ran, given their lines: each `(device index, line, assertions so
    /// far)`.
    fn asserted(&self, lines: &[(usize, u32, u64)]) -> Vec<u32> {
        lines
            .iter()
            .filter(|&&(device, source, asserts)| {
                source >= 1
                    && source <= self.num_sources
                    && asserts > self.seen_asserts.get(&(device, source)).copied().unwrap_or(0)
            })
            .map(|&(_, source, _)| source)
            .collect()
    }

    /// Makes the sources pending that the devices have asserted since the
    /// last call.
    fn take_assertions(&mut self, lines: &[(usize, u32, u64)]) {
        for source in self.asserted(lines) {
            self.pending[source as usize] = true;
        }
        for &(device, source, asserts) in lines {
            self.seen_asserts.insert((device, source), asserts);
        }
    }

    /// Whether the PLIC raises the external interrupt, given the devices'
    /// lines: whether a read of `claim` would return a source.
    pub fn interrupts(&self, lines: &[(usize, u32, u64)]) -> bool {
        let asserted = self.asserted(lines);
        self.best(|source| self.pending[source as usize] || asserted.contains(&source)).is_some()
    }

    /// The source a read of `claim` returns, given which sources are pending.
    fn best(&self, pending: impl Fn(u32) -> bool) -> Option<u32> {
        let mut best: Option<(u32, u32)> = None;
        for source in 1..=self.num_sources {
            let index = source as usize;
            if !pending(source) || self.claimed[index] {
                continue;
            }
            if self.enable[index / 32] & (1 << (index % 32)) == 0 {
                continue;
            }
            let priority = self.priority[index];
            if priority == 0 || priority <= self.threshold {
                continue;
            }
            if best.is_none_or(|(p, s)| priority > p || (priority == p && source < s)) {
                best = Some((priority, source));
            }
        }
        best.map(|(_, source)| source)
    }

    /// The register at `addr` if an access of `size` bytes there lies in the
    /// window. An access in the window that is not one modelled register is
    /// reported.
    fn register<'tcx>(&self, addr: u64, size: u64) -> InterpResult<'tcx, Option<Register>> {
        let end = addr.saturating_add(size);
        if end <= self.base_addr || addr >= self.base_addr + PLIC_WINDOW {
            return interp_ok(None);
        }
        let offset = addr.wrapping_sub(self.base_addr);
        let register = if addr < self.base_addr || size != 4 || !offset.is_multiple_of(4) {
            None
        } else if offset < PRIORITY_END {
            Some(Register::Priority((offset / 4) as usize))
        } else if (PENDING..PENDING_END).contains(&offset) {
            Some(Register::Pending(((offset - PENDING) / 4) as usize))
        } else if (ENABLE..ENABLE_END).contains(&offset) {
            Some(Register::Enable(((offset - ENABLE) / 4) as usize))
        } else if offset == THRESHOLD {
            Some(Register::Threshold)
        } else if offset == CLAIM {
            Some(Register::Claim)
        } else {
            None
        };
        let Some(register) = register else {
            throw_unsup_format!(
                "PLIC at {:#x}: a {size}-byte access at {addr:#x} is not one of its modelled registers \
                 (4-byte `priority`, `pending`, and `enable`, `threshold` and `claim/complete` of context 0)",
                self.base_addr
            );
        };
        interp_ok(Some(register))
    }

    fn read(&mut self, register: Register) -> u32 {
        match register {
            Register::Priority(source) => self.priority[source],
            Register::Pending(word) => {
                let mut bits = 0;
                for bit in 0..32 {
                    if self.pending[word * 32 + bit] {
                        bits |= 1 << bit;
                    }
                }
                bits
            }
            Register::Enable(word) => self.enable[word],
            Register::Threshold => self.threshold,
            Register::Claim => {
                let source = self.best(|source| self.pending[source as usize]).unwrap_or(0);
                if source != 0 {
                    self.pending[source as usize] = false;
                    self.claimed[source as usize] = true;
                }
                source
            }
        }
    }

    fn write(&mut self, register: Register, value: u32) {
        match register {
            Register::Priority(source) => {
                if source >= 1 && source as u32 <= self.num_sources {
                    self.priority[source] = value & PRIORITY_MASK;
                }
            }
            Register::Pending(_) => {} // read-only
            // Source 0 does not exist; its bit can be written all the same.
            Register::Enable(word) => self.enable[word] = value,
            Register::Threshold => self.threshold = value & PRIORITY_MASK,
            Register::Claim => {
                if value >= 1 && value <= self.num_sources {
                    self.claimed[value as usize] = false;
                }
            }
        }
    }
}

impl Device for Plic {
    fn window(&self) -> (u64, u64) {
        (self.base_addr, PLIC_WINDOW)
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
                "PLIC at {:#x}: a volatile access of type `{ty}` at {addr:#x}; only integer accesses are modelled",
                self.base_addr
            );
        }
        self.take_assertions(&this.machine.device_irq_lines());
        match value {
            None => interp_ok(u64::from(self.read(register))),
            Some(value) => {
                self.write(register, u32::try_from(value).unwrap());
                interp_ok(0)
            }
        }
    }
}
