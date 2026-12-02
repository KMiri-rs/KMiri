//! A platform-level interrupt controller (PLIC, the SiFive layout that QEMU's
//! `virt` machine also uses) at the address that `[plic]` in the KMiri config
//! gives, reached through volatile loads and stores.
//!
//! The PLIC collects the interrupt lines of devices ("sources", numbered from
//! 1) and drives the external interrupt of CPU 0. Only that one target
//! (context 0, machine mode of hart 0) is modelled. Its registers, all 4 bytes
//! wide:
//!
//! - `priority[s]` (at `base + 4 * s`): priority of source `s`, 0 to 7; a
//!   source with priority 0 never interrupts.
//! - `pending` (bit `s % 32` of the word at `base + 0x1000 + 4 * (s / 32)`,
//!   read-only): source `s` waits to be claimed.
//! - `enable` (the same layout at `base + 0x2000`): source `s` may interrupt
//!   the target.
//! - `threshold` (at `base + 0x20_0000`): only sources with a priority above
//!   it interrupt the target.
//! - `claim/complete` (at `base + 0x20_0004`): a read returns the pending
//!   enabled source with the highest priority above the threshold (the lowest
//!   number among equals), or 0, and claims it; writing a source's number
//!   completes it.
//!
//! A source is pending while its device holds the line high and the source is
//! not claimed: between claim and completion the PLIC does not forward it. The
//! external interrupt is a level: it is raised while a read of `claim` would
//! return a source. It is delivered as vector 11, its RISC-V `mcause` code,
//! and goes before the CLINT's interrupts when several are pending, as on
//! RISC-V.
//!
//! The only device with an interrupt line is the 16550 UART (`uart16550.rs`).

use rustc_middle::ty;
use serde::Deserialize;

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
    claimed: Vec<bool>,
}

impl Plic {
    pub fn new(config: &PlicConfigToml) -> Self {
        Self {
            base_addr: config.base_addr,
            num_sources: config.num_sources,
            priority: vec![0; PLIC_MAX_SOURCES as usize],
            enable: vec![0; (PLIC_MAX_SOURCES / 32) as usize],
            threshold: 0,
            claimed: vec![false; PLIC_MAX_SOURCES as usize],
        }
    }

    /// Whether source `source` is pending, given the sources whose line is high.
    fn pending(&self, source: u32, raised: &[u32]) -> bool {
        source >= 1
            && source <= self.num_sources
            && raised.contains(&source)
            && !self.claimed[source as usize]
    }

    /// The source a read of `claim` returns, given the sources whose line is
    /// high.
    pub fn best(&self, raised: &[u32]) -> Option<u32> {
        let mut best: Option<(u32, u32)> = None;
        for &source in raised {
            if !self.pending(source, raised) {
                continue;
            }
            let index = source as usize;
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

    fn read(&mut self, register: Register, raised: &[u32]) -> u32 {
        match register {
            Register::Priority(source) => self.priority[source],
            Register::Pending(word) => {
                let mut bits = 0;
                for bit in 0..32 {
                    if self.pending(word as u32 * 32 + bit, raised) {
                        bits |= 1 << bit;
                    }
                }
                bits
            }
            Register::Enable(word) => self.enable[word],
            Register::Threshold => self.threshold,
            Register::Claim => {
                let source = self.best(raised).unwrap_or(0);
                if source != 0 {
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
            Register::Enable(word) => {
                // Source 0 does not exist: its bit is hardwired to 0.
                self.enable[word] = if word == 0 { value & !1 } else { value };
            }
            Register::Threshold => self.threshold = value & PRIORITY_MASK,
            Register::Claim => {
                if value >= 1 && value <= self.num_sources {
                    self.claimed[value as usize] = false;
                }
            }
        }
    }
}

/// Performs the volatile intrinsic `instance` if its pointer lands in the
/// register window of the configured PLIC, and returns whether it did.
pub fn volatile_on_plic<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    instance: ty::Instance<'tcx>,
    args: &[OpTy<'tcx>],
    dest: &PlaceTy<'tcx>,
) -> InterpResult<'tcx, bool> {
    let Some(plic) = &this.machine.plic else { return interp_ok(false) };
    let name = this.tcx.item_name(instance.def_id());
    let (ptr, size, value) = match name.as_str() {
        "volatile_load" | "unaligned_volatile_load" => {
            let [ptr] = args else { return interp_ok(false) };
            (this.read_pointer(ptr)?, dest.layout.size, None)
        }
        "volatile_store" | "unaligned_volatile_store" => {
            let [ptr, val] = args else { return interp_ok(false) };
            (this.read_pointer(ptr)?, val.layout.size, Some(val))
        }
        _ => return interp_ok(false),
    };
    let addr = ptr.addr().bytes();
    let Some(register) = plic.register(addr, size.bytes())? else { return interp_ok(false) };
    let ty = match value {
        None => dest.layout.ty,
        Some(val) => val.layout.ty,
    };
    if !ty.is_integral() {
        throw_unsup_format!(
            "PLIC at {:#x}: a volatile access of type `{ty}` at {addr:#x}; only integer accesses are modelled",
            plic.base_addr
        );
    }
    match value {
        None => {
            let raised = this.machine.plic_raised_sources();
            let read = this.machine.plic.as_mut().unwrap().read(register, &raised);
            this.write_scalar(Scalar::from_uint(read, size), dest)?;
        }
        Some(val) => {
            let value = this.read_scalar(val)?.to_uint(size)?;
            let value = u32::try_from(value).unwrap();
            this.machine.plic.as_mut().unwrap().write(register, value);
        }
    }
    interp_ok(true)
}
