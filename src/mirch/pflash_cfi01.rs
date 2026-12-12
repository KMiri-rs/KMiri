//! A CFI flash with the Intel/Sharp command set, as QEMU's `pflash_cfi01`
//! (`hw/block/pflash_cfi01.c`, QEMU 11.1), at the physical address that a
//! `[[pflash_cfi01]]` entry of the KMiri config gives. QEMU's RISC-V and Arm
//! `virt` machines have two, of 32 MiB each, from 0x2000_0000; the first holds
//! the image of `-drive if=pflash,unit=0`.
//!
//! The flash array is memory: a `[[kalloc]]` region of the KMiri config at
//! the window holds it, and the region's `file` is the image. So a kernel that
//! reads flash through a reference (an application's code and headers, say)
//! reads that memory, as it reads the array on QEMU.
//!
//! Accesses in the window, as QEMU's model makes them:
//!
//! - A load reads the array while the device is in read-array mode (QEMU's
//!   ROMD mode of a ROM device: the load reads the memory itself). After a
//!   command it reads the status register instead, one copy per device in
//!   the bank, until a read-array command.
//! - A store is a command, its low byte the command code, or the data of a
//!   command's second cycle. Single-word program (0x10, 0x40) stores the next
//!   store's value into the array (`stn_le_p`: the bytes are replaced, not
//!   ANDed into what was there). Block erase (0x20) fills the sector the
//!   store addresses with 0xff at once; a confirm (0xd0) or read-array (0xff)
//!   ends it. 0x50 clears the status, 0x70 selects the status register, and
//!   0x00, 0xf0 and 0xff select read-array mode. QEMU takes an unknown code
//!   as read-array, and so does this model.
//! - Program and erase change the array as a device writes memory
//!   (`dma.rs`), with all the checks of a write through a pointer cast from
//!   the address. A reference the kernel holds to the array is therefore
//!   invalidated by the write, as by any write it does not come from.
//!
//! Erase, program (with accesses of 4, 2 and 1 bytes), the status register
//! and the ways back to read-array mode are checked against QEMU 10.2.1
//! (`dev/qemu-reference/riscv-pflash`, `tests/pass/kmiri/qemu-ref-riscv-pflash.rs`).
//!
//! Not modelled, and reported as unsupported: the device identifier (0x90),
//! the CFI query (0x98), block lock (0x60) and buffered program (0xe8). The
//! array is not written back to the file, which QEMU does.

use serde::Deserialize;

use super::bus::{Device, DeviceAccess};
use super::dma::{device_memory_read, device_memory_write};
use crate::*;

/// `[[pflash_cfi01]]` in the KMiri config.
#[derive(Clone, Debug, Deserialize)]
pub struct PflashCfi01ConfigToml {
    /// The physical address of the window, outside RAM. A `[[kalloc]]` region
    /// with the same address and size holds the array.
    pub base_addr: u64,
    /// The size of the array, in bytes.
    pub size: u64,
    /// The size of an erase block (sector), in bytes: a power of two.
    pub sector_size: u64,
    /// The width of one flash device of the bank, in bytes: 2 on QEMU's
    /// `virt` machines, whose bank is 4 bytes wide.
    #[serde(default = "default_device_width")]
    pub device_width: u64,
}

fn default_device_width() -> u64 {
    2
}

const CMD_READ_ARRAY: u8 = 0x00;
const STATUS_READY: u8 = 0x80;

pub struct PflashCfi01 {
    config: PflashCfi01ConfigToml,
    /// QEMU's `cmd`: the command in progress, 0 in read-array mode.
    cmd: u8,
    /// QEMU's `wcycle`: the write cycle of the command in progress.
    wcycle: u8,
    status: u8,
    /// QEMU's ROMD mode: loads read the array.
    romd: bool,
}

impl PflashCfi01 {
    pub fn new(config: &PflashCfi01ConfigToml) -> Self {
        Self { config: config.clone(), cmd: CMD_READ_ARRAY, wcycle: 0, status: 0, romd: true }
    }

    fn read_array_mode(&mut self) {
        self.romd = true;
        self.wcycle = 0;
        self.cmd = CMD_READ_ARRAY;
    }

    /// The status register of each device of the bank, in a load of `size`
    /// bytes.
    fn status_value(&self, size: u64) -> u64 {
        let width = self.config.device_width;
        let mut value = u64::from(self.status);
        let mut shift = width * 8;
        while width > 0 && size > width && shift + width * 8 <= size * 8 {
            value |= u64::from(self.status) << shift;
            shift += width * 8;
        }
        value
    }

    fn write<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        access: &DeviceAccess<'tcx>,
        value: u64,
    ) -> InterpResult<'tcx> {
        let cmd = value as u8;
        if self.wcycle == 0 {
            self.romd = false;
        }
        match (self.wcycle, self.cmd) {
            (0, _) =>
                match cmd {
                    0x00 | 0xf0 | 0xff => self.read_array_mode(),
                    0x10 | 0x40 => {
                        self.wcycle = 1;
                        self.cmd = cmd;
                    }
                    0x20 => {
                        let offset = (access.paddr - self.config.base_addr)
                            & !(self.config.sector_size - 1);
                        let sector = vec![0xff; self.config.sector_size as usize];
                        device_memory_write(this, self.config.base_addr + offset, &sector)?;
                        self.status |= STATUS_READY;
                        self.wcycle = 1;
                        self.cmd = cmd;
                    }
                    0x50 => {
                        self.status = 0;
                        self.read_array_mode();
                    }
                    0x70 => self.cmd = cmd,
                    0x60 | 0x90 | 0x98 | 0xe8 =>
                        throw_unsup_format!(
                            "KMiri: the CFI flash command {cmd:#x} at physical address {:#x} is not modelled",
                            access.paddr
                        ),
                    _ => self.read_array_mode(),
                },
            (1, 0x10 | 0x40) => {
                let bytes = value.to_le_bytes();
                device_memory_write(this, access.paddr, &bytes[..access.size as usize])?;
                self.status |= STATUS_READY;
                self.wcycle = 0;
            }
            (1, 0x20) =>
                if cmd == 0xd0 {
                    self.wcycle = 0;
                    self.status |= STATUS_READY;
                } else {
                    self.read_array_mode();
                },
            _ => self.read_array_mode(),
        }
        interp_ok(())
    }
}

impl Device for PflashCfi01 {
    fn window(&self) -> (u64, u64) {
        (self.config.base_addr, self.config.size)
    }

    fn reads_as_memory(&self) -> bool {
        self.romd
    }

    fn access<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        access: &DeviceAccess<'tcx>,
        value: Option<u64>,
    ) -> InterpResult<'tcx, u64> {
        let (base, size) = self.window();
        if access.paddr < base
            || access.end() > base + size
            || access.size > 4
            || access.ty.is_some_and(|ty| !ty.is_integral())
        {
            throw_unsup_format!(
                "KMiri: a {}-byte access at physical address {:#x} to the CFI flash at {base:#x}, which takes integers of at most 4 bytes within its window",
                access.size,
                access.paddr
            );
        }
        match value {
            None if self.cmd == CMD_READ_ARRAY => {
                let bytes = device_memory_read(this, access.paddr, access.size as usize)?;
                let mut word = [0; 8];
                word[..bytes.len()].copy_from_slice(&bytes);
                interp_ok(u64::from_le_bytes(word))
            }
            None => interp_ok(self.status_value(access.size)),
            Some(value) => {
                self.write(this, access, value)?;
                interp_ok(0)
            }
        }
    }
}
