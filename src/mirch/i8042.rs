//! The i8042 keyboard controller of KMiri's x86 machine, with a PS/2 keyboard
//! and a PS/2 mouse behind it, at I/O ports 0x60 (data) and 0x64 (status and
//! command), as QEMU's `hw/input/pckbd.c` (with `extended-state` on and
//! `kbd-throttle` off, its defaults) and `hw/input/ps2.c` model them on the
//! PC machines. `[i8042]` in the KMiri config adds it.
//!
//! A read of port 0x64 returns the status: bit 0 the output buffer is full,
//! bit 5 its byte comes from the mouse, bit 2 the controller passed its
//! self-test, bits 3 and 4 always set, as on QEMU; the input buffer (bit 1) is
//! never full. A write of port 0x64 is a controller command: read (0x20) or
//! write (0x60) the mode byte, disable or enable the keyboard (0xad, 0xae) or
//! mouse (0xa7, 0xa8) interface, the self-test (0xaa, answers 0x55) and the
//! interface tests (0xab, 0xa9, answer 0), read the input port (0xc0, 0x80)
//! and the output port (0xd0), write the output port (0xd1), put a byte in the
//! output buffer as if the keyboard (0xd2) or mouse (0xd3) sent it, send the
//! next data byte to the mouse (0xd4), the A20 gate (0xdd, 0xdf), and pulses of
//! the output port (0xf0..=0xff); others are ignored, as on QEMU. A write of
//! port 0x60 is the parameter of the last command that takes one, or else a
//! byte for the keyboard. A read of port 0x60 takes the byte in the output
//! buffer; the next pending byte (the controller's answer first, then the
//! keyboard's, then the mouse's, of an interface that is not disabled) then
//! fills it. With the buffer empty, the read returns the byte read last.
//! Accesses are one byte wide.
//!
//! The keyboard (QEMU's MF2 AT keyboard) answers the commands of the PS/2
//! keyboard protocol: reset (0xff, answers 0xfa 0xaa), get ID (0xf2), echo,
//! enable and disable scanning, scan code set (0xf0), LEDs (0xed), typematic
//! rate (0xf3) and the make/break modes; a new command drops the answers to the
//! previous one that were not read. The mouse answers the PS/2 mouse protocol:
//! reset (0xff), get type (0xf2), sample rate (0xf3, with the IntelliMouse
//! detection sequences), resolution (0xe8), status (0xe9), scaling, stream,
//! remote and wrap modes, poll (0xeb, an empty movement packet), enable and
//! disable reporting. An unknown command draws a resend (0xfe) from the
//! keyboard and no answer from the mouse, as on QEMU
//! (`dev/qemu-reference/i8042`, `tests/pass/kmiri/qemu-ref-i8042.rs`).
//!
//! The output buffer drives the keyboard's interrupt line (ISA IRQ 1, pin 1 of
//! the I/O APIC) while it holds a keyboard or controller byte and the mode
//! byte enables keyboard interrupts (bit 0) and the keyboard interface, and
//! the mouse's line (ISA IRQ 12) while it holds a mouse byte and the mode byte
//! enables mouse interrupts (bit 1). As on QEMU, the controller sets its lines
//! each time its state changes, and each time it sets one high is an assertion
//! (`Device::irq_lines`).
//!
//! The controller starts as SeaBIOS, the firmware with which QEMU boots a PC by
//! default, leaves it (`src/hw/ps2port.c`, `ps2_keyboard_setup`): self-tested,
//! mode byte 0x61 (keyboard interrupts, mouse interface disabled, scan code
//! translation), the keyboard reset and scanning in scan code set 2, the mouse
//! as reset, nothing pending, and 0xfa (the keyboard's answer to the enable
//! command) as the byte read last.
//!
//! Not modelled: key presses and mouse movement (no input arrives, so the
//! keyboard sends no scan codes), and a reset of the machine (command 0xfe,
//! a pulse of bit 0, or a write of the output port with bit 0 clear), which is
//! reported.

use std::collections::VecDeque;

use serde::Deserialize;

use super::bus::{Device, DeviceAccess};
use crate::*;

/// `[i8042]` in the KMiri config.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct I8042ConfigToml {
    /// The interrupt line of the keyboard (QEMU's `kbd-irq`, ISA IRQ 1).
    #[serde(default = "default_kbd_irq")]
    pub kbd_irq: u32,
    /// The interrupt line of the mouse (QEMU's `mouse-irq`, ISA IRQ 12).
    #[serde(default = "default_mouse_irq")]
    pub mouse_irq: u32,
}

fn default_kbd_irq() -> u32 {
    1
}

fn default_mouse_irq() -> u32 {
    12
}

/// The ISA interrupt lines, of which the controller can use any (QEMU's
/// `ISA_NUM_IRQS`).
pub const I8042_NUM_IRQS: u32 = 16;

const PORT_DATA: u16 = 0x60;
const PORT_CMD: u16 = 0x64;

// Controller commands.
const CCMD_READ_MODE: u8 = 0x20;
const CCMD_WRITE_MODE: u8 = 0x60;
const CCMD_MOUSE_DISABLE: u8 = 0xa7;
const CCMD_MOUSE_ENABLE: u8 = 0xa8;
const CCMD_TEST_MOUSE: u8 = 0xa9;
const CCMD_SELF_TEST: u8 = 0xaa;
const CCMD_KBD_TEST: u8 = 0xab;
const CCMD_KBD_DISABLE: u8 = 0xad;
const CCMD_KBD_ENABLE: u8 = 0xae;
const CCMD_READ_INPORT: u8 = 0xc0;
const CCMD_READ_OUTPORT: u8 = 0xd0;
const CCMD_WRITE_OUTPORT: u8 = 0xd1;
const CCMD_WRITE_OBUF: u8 = 0xd2;
const CCMD_WRITE_AUX_OBUF: u8 = 0xd3;
const CCMD_WRITE_MOUSE: u8 = 0xd4;
const CCMD_DISABLE_A20: u8 = 0xdd;
const CCMD_ENABLE_A20: u8 = 0xdf;
const CCMD_PULSE_BITS_3_0: u8 = 0xf0;
const CCMD_RESET: u8 = 0xfe;
const CCMD_NO_OP: u8 = 0xff;

// Status register.
const STAT_OBF: u8 = 0x01;
const STAT_SELFTEST: u8 = 0x04;
const STAT_CMD: u8 = 0x08;
const STAT_UNLOCKED: u8 = 0x10;
const STAT_MOUSE_OBF: u8 = 0x20;

// Mode byte.
const MODE_KBD_INT: u8 = 0x01;
const MODE_MOUSE_INT: u8 = 0x02;
const MODE_DISABLE_KBD: u8 = 0x10;
const MODE_DISABLE_MOUSE: u8 = 0x20;
const MODE_KCC: u8 = 0x40;

// Output port.
const OUT_RESET: u8 = 0x01;
const OUT_A20: u8 = 0x02;
const OUT_OBF: u8 = 0x10;
const OUT_MOUSE_OBF: u8 = 0x20;
const OUT_ONES: u8 = 0xcc;

// Pending sources (QEMU's `KBD_PENDING_*`; the keyboard and mouse bits are the
// mode byte's disable bits, so that the mode masks them).
const PENDING_CTRL_KBD: u8 = 0x04;
const PENDING_CTRL_AUX: u8 = 0x08;
const PENDING_KBD: u8 = MODE_DISABLE_KBD;
const PENDING_AUX: u8 = MODE_DISABLE_MOUSE;

#[derive(Clone, Copy, PartialEq)]
enum Source {
    Kbd,
    Mouse,
    Ctrl,
}

// PS/2 protocol.
const REPLY_ACK: u8 = 0xfa;
const REPLY_RESEND: u8 = 0xfe;
const KBD_REPLY_POR: u8 = 0xaa;
const KBD_REPLY_ID: u8 = 0xab;
const KBD_CMD_SET_LEDS: u8 = 0xed;
const KBD_CMD_ECHO: u8 = 0xee;
const KBD_CMD_SCANCODE: u8 = 0xf0;
const KBD_CMD_GET_ID: u8 = 0xf2;
const KBD_CMD_SET_RATE: u8 = 0xf3;
const KBD_CMD_ENABLE: u8 = 0xf4;
const KBD_CMD_RESET_DISABLE: u8 = 0xf5;
const KBD_CMD_RESET_ENABLE: u8 = 0xf6;
const KBD_CMD_SET_TYPEMATIC: u8 = 0xfa;
const KBD_CMD_SET_MAKE_BREAK: u8 = 0xfc;
const KBD_CMD_RESET: u8 = 0xff;
const AUX_SET_SCALE11: u8 = 0xe6;
const AUX_SET_SCALE21: u8 = 0xe7;
const AUX_SET_RES: u8 = 0xe8;
const AUX_GET_SCALE: u8 = 0xe9;
const AUX_SET_STREAM: u8 = 0xea;
const AUX_POLL: u8 = 0xeb;
const AUX_RESET_WRAP: u8 = 0xec;
const AUX_SET_WRAP: u8 = 0xee;
const AUX_SET_REMOTE: u8 = 0xf0;
const AUX_GET_TYPE: u8 = 0xf2;
const AUX_SET_SAMPLE: u8 = 0xf3;
const AUX_ENABLE_DEV: u8 = 0xf4;
const AUX_DISABLE_DEV: u8 = 0xf5;
const AUX_SET_DEFAULT: u8 = 0xf6;
const AUX_RESET: u8 = 0xff;
const MOUSE_STATUS_REMOTE: u8 = 0x40;
const MOUSE_STATUS_ENABLED: u8 = 0x20;
const MOUSE_STATUS_SCALE21: u8 = 0x10;
/// The bytes a PS/2 device queues (QEMU's `PS2_QUEUE_SIZE`); answers to
/// keyboard commands go ahead of the scan codes and are not limited by it.
const PS2_QUEUE_SIZE: usize = 16;

/// The keyboard. With no key presses, its queue holds only answers to
/// commands, and whether it scans and which LEDs are on change nothing.
struct Keyboard {
    queue: VecDeque<u8>,
    /// The byte read last from the queue, which a read of an empty queue
    /// returns again.
    last: u8,
    /// The command whose parameter the next byte is.
    write_cmd: Option<u8>,
    scancode_set: u8,
    translate: bool,
}

impl Keyboard {
    /// What `ps2_reset_keyboard` does.
    fn reset(&mut self) {
        self.scancode_set = 2;
        self.queue.clear();
    }

    /// A byte from the controller (QEMU's `ps2_write_keyboard`): the answers.
    fn write(&mut self, val: u8) -> Vec<u8> {
        // A new command drops the answers to the last one (`ps2_cqueue_reset`).
        self.queue.clear();
        match self.write_cmd.take() {
            None =>
                match val {
                    0x00 => vec![REPLY_ACK],
                    0x05 => vec![REPLY_RESEND],
                    KBD_CMD_GET_ID =>
                        vec![REPLY_ACK, KBD_REPLY_ID, if self.translate { 0x41 } else { 0x83 }],
                    KBD_CMD_ECHO => vec![KBD_CMD_ECHO],
                    KBD_CMD_ENABLE => vec![REPLY_ACK],
                    KBD_CMD_SCANCODE | KBD_CMD_SET_LEDS | KBD_CMD_SET_RATE
                    | KBD_CMD_SET_MAKE_BREAK => {
                        self.write_cmd = Some(val);
                        vec![REPLY_ACK]
                    }
                    KBD_CMD_RESET_DISABLE | KBD_CMD_RESET_ENABLE => {
                        self.reset();
                        vec![REPLY_ACK]
                    }
                    KBD_CMD_RESET => {
                        self.reset();
                        vec![REPLY_ACK, KBD_REPLY_POR]
                    }
                    KBD_CMD_SET_TYPEMATIC => vec![REPLY_ACK],
                    _ => vec![REPLY_RESEND],
                },
            Some(KBD_CMD_SCANCODE) =>
                match val {
                    0 => vec![REPLY_ACK, self.scancode_set_id()],
                    1..=3 => {
                        self.scancode_set = val;
                        vec![REPLY_ACK]
                    }
                    _ => vec![REPLY_RESEND],
                },
            // KBD_CMD_SET_LEDS, KBD_CMD_SET_RATE, KBD_CMD_SET_MAKE_BREAK.
            Some(_) => vec![REPLY_ACK],
        }
    }

    /// The scan code set as the keyboard reports it: through the controller's
    /// translation (QEMU's `translate_table`) if that is on.
    fn scancode_set_id(&self) -> u8 {
        if !self.translate {
            return self.scancode_set;
        }
        match self.scancode_set {
            1 => 0x43,
            2 => 0x41,
            3 => 0x3f,
            _ => unreachable!(),
        }
    }
}

/// The mouse.
struct Mouse {
    queue: VecDeque<u8>,
    last: u8,
    write_cmd: Option<u8>,
    status: u8,
    resolution: u8,
    sample_rate: u8,
    wrap: bool,
    mouse_type: u8,
    detect_state: u8,
}

impl Mouse {
    fn new() -> Self {
        Self {
            queue: VecDeque::new(),
            last: 0,
            write_cmd: None,
            status: 0,
            resolution: 0,
            sample_rate: 0,
            wrap: false,
            mouse_type: 0,
            detect_state: 0,
        }
    }

    /// Queues `bytes` if they all fit (QEMU's `ps2_queue_*`), and returns
    /// whether they did.
    fn queue(&mut self, bytes: &[u8]) -> bool {
        if PS2_QUEUE_SIZE - self.queue.len() < bytes.len() {
            return false;
        }
        self.queue.extend(bytes);
        true
    }

    /// A byte from the controller (QEMU's `ps2_write_mouse`). Returns whether
    /// the mouse queued bytes (and so raised its line).
    fn write(&mut self, val: u8) -> bool {
        match self.write_cmd.take() {
            None => {
                if self.wrap {
                    if val == AUX_RESET_WRAP {
                        self.wrap = false;
                        return self.queue(&[REPLY_ACK]);
                    } else if val != AUX_RESET {
                        return self.queue(&[val]);
                    }
                }
                match val {
                    AUX_SET_SCALE11 => {
                        self.status &= !MOUSE_STATUS_SCALE21;
                        self.queue(&[REPLY_ACK])
                    }
                    AUX_SET_SCALE21 => {
                        self.status |= MOUSE_STATUS_SCALE21;
                        self.queue(&[REPLY_ACK])
                    }
                    AUX_SET_STREAM => {
                        self.status &= !MOUSE_STATUS_REMOTE;
                        self.queue(&[REPLY_ACK])
                    }
                    AUX_SET_WRAP => {
                        self.wrap = true;
                        self.queue(&[REPLY_ACK])
                    }
                    AUX_SET_REMOTE => {
                        self.status |= MOUSE_STATUS_REMOTE;
                        self.queue(&[REPLY_ACK])
                    }
                    AUX_GET_TYPE => self.queue(&[REPLY_ACK, self.mouse_type]),
                    AUX_SET_RES | AUX_SET_SAMPLE => {
                        self.write_cmd = Some(val);
                        self.queue(&[REPLY_ACK])
                    }
                    AUX_GET_SCALE =>
                        self.queue(&[REPLY_ACK, self.status, self.resolution, self.sample_rate]),
                    AUX_POLL => {
                        let acked = self.queue(&[REPLY_ACK]);
                        // `ps2_mouse_send_packet` with no movement and no
                        // buttons: 3 bytes, or 4 for an IntelliMouse.
                        let packet: &[u8] =
                            if self.mouse_type != 0 { &[0x08, 0, 0, 0] } else { &[0x08, 0, 0] };
                        self.queue(packet) || acked
                    }
                    AUX_ENABLE_DEV => {
                        self.status |= MOUSE_STATUS_ENABLED;
                        self.queue(&[REPLY_ACK])
                    }
                    AUX_DISABLE_DEV => {
                        self.status &= !MOUSE_STATUS_ENABLED;
                        self.queue(&[REPLY_ACK])
                    }
                    AUX_SET_DEFAULT => {
                        self.sample_rate = 100;
                        self.resolution = 2;
                        self.status = 0;
                        self.queue(&[REPLY_ACK])
                    }
                    AUX_RESET => {
                        self.sample_rate = 100;
                        self.resolution = 2;
                        self.status = 0;
                        self.mouse_type = 0;
                        self.queue.clear();
                        self.queue(&[REPLY_ACK, 0xaa, self.mouse_type])
                    }
                    // QEMU's mouse does not answer a command it does not know.
                    _ => false,
                }
            }
            Some(AUX_SET_SAMPLE) => {
                self.sample_rate = val;
                self.detect_state = match (self.detect_state, val) {
                    (0, 200) => 1,
                    (1, 100) => 2,
                    (1, 200) => 3,
                    (2, 80) => {
                        self.mouse_type = 3; // IMPS/2
                        0
                    }
                    (3, 80) => {
                        self.mouse_type = 4; // IMEX
                        0
                    }
                    _ => 0,
                };
                self.queue(&[REPLY_ACK])
            }
            // AUX_SET_RES.
            Some(_) => {
                self.resolution = val;
                self.queue(&[REPLY_ACK])
            }
        }
    }
}

pub struct I8042 {
    kbd_irq: u32,
    mouse_irq: u32,
    mode: u8,
    status: u8,
    outport: u8,
    /// The controller command whose parameter the next data byte is (0: none).
    write_cmd: u8,
    pending: u8,
    /// The controller's answer (QEMU's `cbdata`).
    cbdata: u8,
    /// Where the byte in the output buffer comes from.
    obsrc: Source,
    /// The byte read last from port 0x60.
    obdata: u8,
    kbd: Keyboard,
    mouse: Mouse,
    kbd_asserts: u64,
    mouse_asserts: u64,
}

impl I8042 {
    pub fn new(config: &I8042ConfigToml) -> Self {
        Self {
            kbd_irq: config.kbd_irq,
            mouse_irq: config.mouse_irq,
            mode: MODE_KBD_INT | MODE_DISABLE_MOUSE | MODE_KCC,
            status: STAT_CMD | STAT_UNLOCKED | STAT_SELFTEST,
            outport: OUT_RESET | OUT_A20 | OUT_ONES,
            write_cmd: 0,
            pending: 0,
            cbdata: 0,
            obsrc: Source::Kbd,
            obdata: REPLY_ACK,
            kbd: Keyboard {
                queue: VecDeque::new(),
                last: REPLY_ACK,
                write_cmd: None,
                scancode_set: 2,
                translate: true,
            },
            mouse: Mouse::new(),
            kbd_asserts: 0,
            mouse_asserts: 0,
        }
    }

    /// QEMU's `kbd_update_irq_lines`: sets both lines from the output buffer.
    fn update_irq_lines(&mut self) {
        if self.status & STAT_OBF == 0 {
            return;
        }
        if self.status & STAT_MOUSE_OBF != 0 {
            if self.mode & MODE_MOUSE_INT != 0 {
                self.mouse_asserts += 1;
            }
        } else if self.mode & MODE_KBD_INT != 0 && self.mode & MODE_DISABLE_KBD == 0 {
            self.kbd_asserts += 1;
        }
    }

    fn deassert_irq(&mut self) {
        self.status &= !(STAT_OBF | STAT_MOUSE_OBF);
        self.outport &= !(OUT_OBF | OUT_MOUSE_OBF);
        self.update_irq_lines();
    }

    /// The pending sources whose interface the mode byte does not disable.
    fn pending(&self) -> u8 {
        self.pending & (!self.mode | !(PENDING_KBD | PENDING_AUX))
    }

    /// QEMU's `kbd_update_irq`: fills the output buffer from the first pending
    /// source.
    fn update_irq(&mut self) {
        let pending = self.pending();
        self.status &= !(STAT_OBF | STAT_MOUSE_OBF);
        self.outport &= !(OUT_OBF | OUT_MOUSE_OBF);
        if pending != 0 {
            self.status |= STAT_OBF;
            self.outport |= OUT_OBF;
            self.obsrc = if pending & PENDING_CTRL_KBD != 0 {
                Source::Ctrl
            } else if pending & PENDING_CTRL_AUX != 0 {
                self.status |= STAT_MOUSE_OBF;
                self.outport |= OUT_MOUSE_OBF;
                Source::Ctrl
            } else if pending & PENDING_KBD != 0 {
                Source::Kbd
            } else {
                self.status |= STAT_MOUSE_OBF;
                self.outport |= OUT_MOUSE_OBF;
                Source::Mouse
            };
        }
        self.update_irq_lines();
    }

    /// QEMU's `kbd_safe_update_irq`: fills an empty output buffer.
    fn safe_update_irq(&mut self) {
        if self.status & STAT_OBF == 0 && self.pending() != 0 {
            self.update_irq();
        }
    }

    /// The line of a PS/2 device went to `level` (QEMU's
    /// `kbd_update_{kbd,aux}_irq`).
    fn ps2_line(&mut self, bit: u8, level: bool) {
        if level {
            self.pending |= bit;
        } else {
            self.pending &= !bit;
        }
        self.safe_update_irq();
    }

    /// QEMU's `kbd_queue`: the controller's own answer.
    fn queue_ctrl(&mut self, byte: u8, aux: bool) {
        self.cbdata = byte;
        self.pending &= !(PENDING_CTRL_KBD | PENDING_CTRL_AUX);
        self.pending |= if aux { PENDING_CTRL_AUX } else { PENDING_CTRL_KBD };
        self.safe_update_irq();
    }

    fn write_outport<'tcx>(&mut self, val: u8) -> InterpResult<'tcx> {
        self.outport = val;
        if val & OUT_RESET == 0 {
            throw_unsup_format!(
                "i8042: the kernel reset the machine (output port {val:#04x}); KMiri does not model a reset"
            );
        }
        interp_ok(())
    }

    fn write_command<'tcx>(&mut self, mut val: u8) -> InterpResult<'tcx> {
        if val & CCMD_PULSE_BITS_3_0 == CCMD_PULSE_BITS_3_0 {
            val = if val & 1 == 0 { CCMD_RESET } else { CCMD_NO_OP };
        }
        match val {
            CCMD_READ_MODE => self.queue_ctrl(self.mode, false),
            CCMD_WRITE_MODE | CCMD_WRITE_OBUF | CCMD_WRITE_AUX_OBUF | CCMD_WRITE_MOUSE
            | CCMD_WRITE_OUTPORT => self.write_cmd = val,
            CCMD_MOUSE_DISABLE => self.mode |= MODE_DISABLE_MOUSE,
            CCMD_MOUSE_ENABLE => {
                self.mode &= !MODE_DISABLE_MOUSE;
                self.safe_update_irq();
            }
            CCMD_TEST_MOUSE | CCMD_KBD_TEST => self.queue_ctrl(0x00, false),
            CCMD_SELF_TEST => {
                self.status |= STAT_SELFTEST;
                self.queue_ctrl(0x55, false);
            }
            CCMD_KBD_DISABLE => self.mode |= MODE_DISABLE_KBD,
            CCMD_KBD_ENABLE => {
                self.mode &= !MODE_DISABLE_KBD;
                self.safe_update_irq();
            }
            CCMD_READ_INPORT => self.queue_ctrl(0x80, false),
            CCMD_READ_OUTPORT => self.queue_ctrl(self.outport, false),
            CCMD_ENABLE_A20 => self.outport |= OUT_A20,
            CCMD_DISABLE_A20 => self.outport &= !OUT_A20,
            CCMD_RESET =>
                throw_unsup_format!(
                    "i8042: the kernel reset the machine (command {val:#04x}); KMiri does not model a reset"
                ),
            // CCMD_NO_OP, and the commands QEMU does not know.
            _ => {}
        }
        interp_ok(())
    }

    fn read_data(&mut self) -> u8 {
        if self.status & STAT_OBF != 0 {
            self.deassert_irq();
            self.obdata = match self.obsrc {
                // `ps2_read_data`: a read of a byte lowers the line of the
                // PS/2 device, which rises again if more bytes wait.
                Source::Kbd =>
                    match self.kbd.queue.pop_front() {
                        Some(byte) => {
                            self.kbd.last = byte;
                            self.ps2_line(PENDING_KBD, false);
                            if !self.kbd.queue.is_empty() {
                                self.ps2_line(PENDING_KBD, true);
                            }
                            byte
                        }
                        None => self.kbd.last,
                    },
                Source::Mouse =>
                    match self.mouse.queue.pop_front() {
                        Some(byte) => {
                            self.mouse.last = byte;
                            self.ps2_line(PENDING_AUX, false);
                            if !self.mouse.queue.is_empty() {
                                self.ps2_line(PENDING_AUX, true);
                            }
                            byte
                        }
                        None => self.mouse.last,
                    },
                Source::Ctrl => {
                    // `kbd_dequeue`.
                    self.pending &= !(PENDING_CTRL_KBD | PENDING_CTRL_AUX);
                    if self.pending() != 0 {
                        self.update_irq();
                    }
                    self.cbdata
                }
            };
        }
        self.obdata
    }

    fn write_data<'tcx>(&mut self, val: u8) -> InterpResult<'tcx> {
        match std::mem::take(&mut self.write_cmd) {
            0 => {
                let answers = self.kbd.write(val);
                self.kbd.queue.extend(&answers);
                if !answers.is_empty() {
                    self.ps2_line(PENDING_KBD, true);
                }
                // Sending data to the keyboard enables its interface again.
                self.mode &= !MODE_DISABLE_KBD;
                self.safe_update_irq();
            }
            CCMD_WRITE_MODE => {
                self.mode = val;
                self.kbd.translate = val & MODE_KCC != 0;
                self.update_irq_lines();
                self.safe_update_irq();
            }
            CCMD_WRITE_OBUF => self.queue_ctrl(val, false),
            CCMD_WRITE_AUX_OBUF => self.queue_ctrl(val, true),
            CCMD_WRITE_OUTPORT => self.write_outport(val)?,
            CCMD_WRITE_MOUSE => {
                if self.mouse.write(val) {
                    self.ps2_line(PENDING_AUX, true);
                }
                // Sending data to the mouse enables its interface again.
                self.mode &= !MODE_DISABLE_MOUSE;
                self.safe_update_irq();
            }
            _ => unreachable!(),
        }
        interp_ok(())
    }
}

impl Device for I8042 {
    fn window(&self) -> (u64, u64) {
        (0, 0)
    }

    fn port_ranges(&self) -> Vec<(u16, u16)> {
        vec![(PORT_DATA, 1), (PORT_CMD, 1)]
    }

    fn port_access<'tcx>(
        &mut self,
        _this: &mut MiriInterpCx<'tcx>,
        port: u16,
        size: u64,
        value: Option<u32>,
    ) -> InterpResult<'tcx, u32> {
        if size != 1 || (port != PORT_DATA && port != PORT_CMD) {
            throw_unsup_format!(
                "i8042: a {size}-byte access at port {port:#x}; its registers are one byte at ports 0x60 and 0x64"
            );
        }
        let read = match (port, value) {
            (PORT_DATA, None) => self.read_data(),
            (PORT_DATA, Some(val)) => {
                self.write_data(val as u8)?;
                0
            }
            (_, None) => self.status,
            (_, Some(val)) => {
                self.write_command(val as u8)?;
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
        unreachable!("the i8042 has no register window")
    }

    fn irq_lines(&self) -> Vec<(u32, u64)> {
        vec![(self.kbd_irq, self.kbd_asserts), (self.mouse_irq, self.mouse_asserts)]
    }
}
