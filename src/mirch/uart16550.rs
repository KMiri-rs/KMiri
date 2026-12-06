//! A 16550-compatible UART at the address that `[[uart16550]]` in the KMiri
//! config gives, on the device bus (`bus.rs`).
//!
//! Without an MMU a kernel reaches device registers by plain volatile
//! accesses to their physical address. The memory under the register window is
//! an ordinary allocation (a `[[kalloc]]` entry), so references to the
//! register block stay valid; the volatile accesses inside the window go to
//! this model instead of that memory.
//!
//! The model follows the 16550 of QEMU (`hw/char/serial.c`), which the QEMU
//! `virt` machines that kernels run on natively have, with its reset values:
//!
//! - Transmit: a byte written to THR goes to standard output at once, so the
//!   transmit holding register and the transmitter are always empty.
//! - Receive: the input is the `[[uart16550.input]]` entries of the config, in
//!   order. The bytes of an entry arrive `delay` ticks of the machine's time (`clock.rs`)
//!   (`clint.rs`) after the UART has sent its `after` text since the previous
//!   entry arrived (`after` empty: from then on), as a test script types into
//!   QEMU's console a while after it sees a prompt. Arrived bytes
//!   enter the receiver as fast as it takes them, as QEMU lets its character
//!   backend deliver them: with the FIFO (FCR bit 0) while it holds fewer
//!   bytes than its trigger level, one more once it holds more, and none while
//!   it is full; without it, one byte into RBR while it is empty. So no byte
//!   is lost to an overrun.
//! - Interrupts are levels, and IIR reports one of them, in QEMU's order:
//!   character timeout, received data available, transmit holding register
//!   empty. Each is enabled by its IER bit, and while one is raised the UART
//!   drives its interrupt line, which goes to source `irq` of the PLIC
//!   (`plic.rs`) if the config names one; otherwise no interrupt reaches a
//!   CPU.
//!   - Received data available: data is ready, with the FIFO at least its
//!     trigger level.
//!   - Character timeout: the FIFO holds fewer bytes than its trigger level.
//!     QEMU raises it once no byte has come or gone for four character times;
//!     here no more bytes come in that state, and the four character times are
//!     taken to have passed by the next access, as on a slow enough CPU.
//!   - Transmit holding register empty: raised by a sent byte, by turning it
//!     on in IER, and by a transmit FIFO reset; reading IIR while it reports
//!     this interrupt ends it.
//!
//!   Receive errors and modem status changes never occur, so neither do their
//!   interrupts.
//! - LSR reads "data ready" while received bytes wait, and "transmit holding
//!   register empty" and "transmitter empty" always. MSR reads "carrier
//!   detect", "data set ready" and "clear to send". The divisor latch, LCR,
//!   MCR and the scratch register read back what was written. Loopback mode
//!   (MCR bit 4) is not modelled: sending a byte in it is reported.
//!
//! Register `n` is at offset `n << reg_shift`; an access may be up to
//! `1 << reg_shift` bytes wide and uses its low 8 bits.

use std::collections::VecDeque;
use std::io::Write;

use serde::Deserialize;

use super::bus::{Device, DeviceAccess};
use crate::*;

/// `[[uart16550]]` in the KMiri config.
#[derive(Clone, Debug, Deserialize)]
pub struct Uart16550ConfigToml {
    /// Physical address of register 0.
    pub base_addr: u64,
    /// Register `n` is at `base_addr + (n << reg_shift)`.
    #[serde(default)]
    pub reg_shift: u32,
    /// The PLIC source that the UART's interrupt line is wired to, if any.
    #[serde(default)]
    pub irq: Option<u32>,
    /// What the UART receives.
    #[serde(default)]
    pub input: Vec<Uart16550InputToml>,
}

/// `[[uart16550.input]]` in the KMiri config: bytes that arrive `delay`
/// ticks of the machine's time (`clock.rs`) after the UART has sent `after`.
#[derive(Clone, Debug, Deserialize)]
pub struct Uart16550InputToml {
    #[serde(default)]
    pub after: String,
    #[serde(default)]
    pub delay: u64,
    pub bytes: String,
}

const LCR_DLAB: u8 = 0x80;
const FCR_FIFO_ENABLE: u8 = 0x01;
const FCR_RECEIVE_RESET: u8 = 0x02;
const FCR_TRANSMIT_RESET: u8 = 0x04;
/// The FCR bits that stick: FIFO enable, DMA mode, trigger level.
const FCR_STICKY: u8 = 0xc9;
const IER_RDI: u8 = 0x01;
const IER_THRI: u8 = 0x02;
/// IER has four bits.
const IER_MASK: u8 = 0x0f;
const IIR_NO_INTERRUPT: u8 = 0x01;
const IIR_THRI: u8 = 0x02;
const IIR_RDI: u8 = 0x04;
const IIR_TIMEOUT: u8 = 0x0c;
const IIR_FIFOS_ENABLED: u8 = 0xc0;
const LSR_DATA_READY: u8 = 0x01;
/// Transmit holding register empty and transmitter empty.
const LSR_TRANSMIT_EMPTY: u8 = 0x60;
const MCR_OUT2: u8 = 0x08;
const MCR_LOOP: u8 = 0x10;
/// MCR has five bits.
const MCR_MASK: u8 = 0x1f;
/// Carrier detect, data set ready, clear to send.
const MSR_LINES: u8 = 0xb0;
/// QEMU's reset divisor: 9600 baud.
const RESET_DIVISOR: u8 = 0x0c;
const FIFO_SIZE: usize = 16;

pub struct Uart16550 {
    base_addr: u64,
    reg_shift: u32,
    irq: Option<u32>,
    /// "Transmit holding register empty" has happened and has not been
    /// acknowledged since.
    thr_ipending: bool,
    ier: u8,
    fcr: u8,
    lcr: u8,
    mcr: u8,
    scr: u8,
    dll: u8,
    dlm: u8,
    /// Received bytes not read yet: the FIFO, or RBR (at most one byte)
    /// without it.
    received: VecDeque<u8>,
    /// What reading RBR without the FIFO returns: the last byte received.
    rbr: u8,
    /// The input entries whose bytes have not arrived.
    input: VecDeque<Uart16550InputToml>,
    /// The last bytes sent since the previous entry arrived, as many as the
    /// `after` of the next one.
    sent: Vec<u8>,
    /// The entry whose `after` has been sent, with the time at which its
    /// bytes arrive.
    scheduled: Option<(u64, Vec<u8>)>,
    /// The time the model has been brought up to (`Device::advance`).
    now: u64,
    /// Arrived bytes that the receiver has not taken yet.
    arrived: VecDeque<u8>,
}

impl Uart16550 {
    pub fn new(config: &Uart16550ConfigToml) -> Self {
        let mut uart = Self {
            base_addr: config.base_addr,
            reg_shift: config.reg_shift,
            irq: config.irq,
            thr_ipending: false,
            ier: 0,
            fcr: 0,
            lcr: 0,
            mcr: MCR_OUT2,
            scr: 0,
            dll: RESET_DIVISOR,
            dlm: 0,
            received: VecDeque::new(),
            rbr: 0,
            input: config.input.iter().cloned().collect(),
            sent: Vec::new(),
            scheduled: None,
            now: 0,
            arrived: VecDeque::new(),
        };
        uart.deliver();
        uart
    }

    /// The register at `addr` if an access of `size` bytes there lies in the
    /// window. An access that overlaps the window without fitting one register
    /// is reported.
    fn register<'tcx>(&self, addr: u64, size: u64) -> InterpResult<'tcx, Option<u64>> {
        let end = addr.saturating_add(size);
        if end <= self.base_addr || addr >= self.base_addr + (8 << self.reg_shift) {
            return interp_ok(None);
        }
        let offset = addr.wrapping_sub(self.base_addr);
        let stride = 1u64 << self.reg_shift;
        if addr < self.base_addr || !offset.is_multiple_of(stride) || size > stride {
            throw_unsup_format!(
                "16550 UART at {:#x}: a {size}-byte access at {addr:#x} does not fit one register",
                self.base_addr
            );
        }
        interp_ok(Some(offset >> self.reg_shift))
    }

    fn fifo_enabled(&self) -> bool {
        self.fcr & FCR_FIFO_ENABLE != 0
    }

    fn trigger_level(&self) -> usize {
        [1, 4, 8, 14][usize::from(self.fcr >> 6)]
    }

    /// How many more bytes the receiver takes now (QEMU's
    /// `serial_can_receive`).
    fn room(&self) -> usize {
        let held = self.received.len();
        if !self.fifo_enabled() {
            usize::from(held == 0)
        } else if held == FIFO_SIZE {
            0
        } else if held <= self.trigger_level() {
            self.trigger_level() - held
        } else {
            1
        }
    }

    /// Schedules the entries whose `after` has been sent, lets those due by
    /// `now` arrive, and moves arrived bytes into the receiver while it takes
    /// them.
    fn deliver(&mut self) {
        let now = self.now;
        loop {
            if let Some((due, _)) = &self.scheduled {
                if *due > now {
                    break;
                }
                let (_, bytes) = self.scheduled.take().unwrap();
                self.arrived.extend(bytes);
                self.sent.clear();
                continue;
            }
            let Some(entry) = self.input.front() else { break };
            if !self.sent.ends_with(entry.after.as_bytes()) {
                break;
            }
            let entry = self.input.pop_front().unwrap();
            self.scheduled = Some((now.saturating_add(entry.delay), entry.bytes.into_bytes()));
        }
        loop {
            if self.room() == 0 {
                break;
            }
            let Some(byte) = self.arrived.pop_front() else { break };
            self.received.push_back(byte);
        }
    }

    /// The raised interrupt that IIR reports.
    fn interrupt(&self) -> Option<u8> {
        let data = !self.received.is_empty();
        let below_level = self.received.len() < self.trigger_level();
        if self.ier & IER_RDI != 0 && data && self.fifo_enabled() && below_level {
            Some(IIR_TIMEOUT)
        } else if self.ier & IER_RDI != 0 && data {
            Some(IIR_RDI)
        } else if self.ier & IER_THRI != 0 && self.thr_ipending {
            Some(IIR_THRI)
        } else {
            None
        }
    }

    fn read(&mut self, reg: u64) -> u8 {
        let dlab = self.lcr & LCR_DLAB != 0;
        match reg {
            0 if dlab => self.dll,
            0 => {
                let byte = if self.fifo_enabled() {
                    self.received.pop_front().unwrap_or(0)
                } else {
                    if let Some(byte) = self.received.pop_front() {
                        self.rbr = byte;
                    }
                    self.rbr
                };
                self.deliver();
                byte
            }
            1 if dlab => self.dlm,
            1 => self.ier,
            2 => {
                let id = self.interrupt();
                if id == Some(IIR_THRI) {
                    // Reading IIR while it reports this interrupt acknowledges it.
                    self.thr_ipending = false;
                }
                id.unwrap_or(IIR_NO_INTERRUPT)
                    | if self.fifo_enabled() { IIR_FIFOS_ENABLED } else { 0 }
            }
            3 => self.lcr,
            4 => self.mcr,
            5 => LSR_TRANSMIT_EMPTY | if self.received.is_empty() { 0 } else { LSR_DATA_READY },
            6 => MSR_LINES,
            7 => self.scr,
            _ => unreachable!(),
        }
    }

    fn write<'tcx>(&mut self, reg: u64, value: u8) -> InterpResult<'tcx> {
        let dlab = self.lcr & LCR_DLAB != 0;
        match reg {
            0 if dlab => self.dll = value,
            0 => {
                if self.mcr & MCR_LOOP != 0 {
                    throw_unsup_format!(
                        "16550 UART at {:#x}: sending a byte in loopback mode (MCR bit 4), which is not modelled",
                        self.base_addr
                    );
                }
                let mut stdout = std::io::stdout();
                let _ignore = stdout.write_all(&[value]);
                let _ignore = stdout.flush();
                // The byte is gone at once: the register is empty again.
                self.thr_ipending = true;
                if let Some(entry) = self.input.front() {
                    self.sent.push(value);
                    let excess = self.sent.len().saturating_sub(entry.after.len());
                    self.sent.drain(..excess);
                }
                self.deliver();
            }
            1 if dlab => self.dlm = value,
            1 => {
                let value = value & IER_MASK;
                // Turning the transmit interrupt on while the register is empty
                // raises it, even if an IIR read had acknowledged it before;
                // turning it off drops it (what QEMU's 16550 does).
                if (self.ier ^ value) & IER_THRI != 0 {
                    self.thr_ipending = value & IER_THRI != 0;
                }
                self.ier = value;
            }
            2 => {
                let mut value = value;
                // Turning the FIFOs on or off resets them.
                if (value ^ self.fcr) & FCR_FIFO_ENABLE != 0 {
                    value |= FCR_RECEIVE_RESET | FCR_TRANSMIT_RESET;
                }
                if value & FCR_RECEIVE_RESET != 0 {
                    self.received.clear();
                }
                if value & FCR_TRANSMIT_RESET != 0 {
                    self.thr_ipending = true;
                }
                self.fcr = value & FCR_STICKY;
                self.deliver();
            }
            3 => self.lcr = value,
            4 => self.mcr = value & MCR_MASK,
            5 | 6 => {} // read-only
            7 => self.scr = value,
            _ => unreachable!(),
        }
        interp_ok(())
    }
}

impl Device for Uart16550 {
    fn window(&self) -> (u64, u64) {
        (self.base_addr, 8 << self.reg_shift)
    }

    fn access<'tcx>(
        &mut self,
        _this: &mut MiriInterpCx<'tcx>,
        access: &DeviceAccess<'tcx>,
        value: Option<u64>,
    ) -> InterpResult<'tcx, u64> {
        let addr = access.paddr;
        let reg = self.register(addr, access.size)?.unwrap();
        if let Some(ty) = access.ty
            && !ty.is_integral()
        {
            throw_unsup_format!(
                "16550 UART at {:#x}: a volatile access of type `{ty}` at {addr:#x}; only integer accesses are modelled",
                self.base_addr
            );
        }
        match value {
            None => interp_ok(u64::from(self.read(reg))),
            Some(value) => {
                self.write(reg, value as u8)?;
                interp_ok(0)
            }
        }
    }

    /// The PLIC source of the interrupt line, if it is connected and high.
    fn raised_irq(&self) -> Option<u32> {
        self.irq.filter(|_| self.interrupt().is_some())
    }

    fn next_event(&self) -> Option<u64> {
        self.scheduled.as_ref().map(|&(due, _)| due)
    }

    fn advance<'tcx>(&mut self, _this: &mut MiriInterpCx<'tcx>, now: u64) -> InterpResult<'tcx> {
        self.now = now;
        self.deliver();
        interp_ok(())
    }
}
