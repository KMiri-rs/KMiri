//! QEMU's `isa-debug-exit` device (`hw/misc/debugexit.c`, QEMU 10.2.1), which
//! a kernel under test writes to in order to end QEMU with a status of its
//! choice: `iosize` I/O ports at `iobase`. A write of `val`, of any width at
//! any of the ports, ends the run with exit code `(val << 1) | 1`, as QEMU
//! calls `exit` with it (the status a parent sees is its low 8 bits). A read
//! returns 0.
//!
//! `[isa_debug_exit]` in the KMiri config adds the device, as
//! `-device isa-debug-exit` does on QEMU, with QEMU's defaults for `iobase`
//! (0x501) and `iosize` (2).

use serde::Deserialize;

use super::bus::{Device, DeviceAccess};
use crate::*;

/// `[isa_debug_exit]` in the KMiri config.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IsaDebugExitConfigToml {
    /// The first port.
    #[serde(default = "default_iobase")]
    pub iobase: u16,
    /// The number of ports.
    #[serde(default = "default_iosize")]
    pub iosize: u16,
}

fn default_iobase() -> u16 {
    0x501
}

fn default_iosize() -> u16 {
    2
}

pub struct IsaDebugExit {
    iobase: u16,
    iosize: u16,
}

impl IsaDebugExit {
    pub fn new(config: &IsaDebugExitConfigToml) -> Self {
        Self { iobase: config.iobase, iosize: config.iosize }
    }
}

impl Device for IsaDebugExit {
    fn window(&self) -> (u64, u64) {
        (0, 0)
    }

    fn port_ranges(&self) -> Vec<(u16, u16)> {
        vec![(self.iobase, self.iosize)]
    }

    fn port_access<'tcx>(
        &mut self,
        _this: &mut MiriInterpCx<'tcx>,
        _port: u16,
        _size: u64,
        value: Option<u32>,
    ) -> InterpResult<'tcx, u32> {
        let Some(val) = value else { return interp_ok(0) };
        let exit_code = ((val << 1 | 1) & 0xff) as i32;
        eprintln!("[kmiri] isa-debug-exit: {val:#x} written, exit code {exit_code}");
        throw_machine_stop!(TerminationInfo::Exit { exit_code, leak_check: false })
    }

    fn access<'tcx>(
        &mut self,
        _this: &mut MiriInterpCx<'tcx>,
        _access: &DeviceAccess<'tcx>,
        _value: Option<u64>,
    ) -> InterpResult<'tcx, u64> {
        unreachable!("the isa-debug-exit device has no register window")
    }
}
