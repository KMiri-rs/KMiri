//! A virtio keyboard (VIRTIO 1.3, section 5.8, the input device), behind
//! either transport: `[[virtio_keyboard]]` puts one on the virtio MMIO
//! transport (`virtio_mmio.rs`), `[[virtio_keyboard_pci]]` on virtio-pci
//! (`virtio_pci.rs`).
//!
//! It is QEMU's `virtio-keyboard-device` and `virtio-keyboard-pci`
//! (`hw/input/virtio-input.c` and `virtio-input-hid.c`, QEMU 10.2.1), as its
//! drivers see it:
//!
//! - Features: none of its own; the ring features of the other devices.
//! - Queues: two of 64 entries, the event queue (device to driver) and the
//!   status queue (driver to device).
//! - Configuration: the driver writes `select` and `subsel` and reads `size`
//!   and the data of the entry they name: the name "QEMU Virtio Keyboard"
//!   (`ID_NAME`, 21 bytes with the terminating zero), the IDs (`ID_DEVIDS`:
//!   bus 0x06, vendor 0x0627, product 1, version 1) and the event bits
//!   (`EV_BITS`) of `EV_KEY` (the Linux key code of each of QEMU's key names,
//!   `KEYS`), `EV_REP` (none) and `EV_LED` (num, caps and scroll lock). There
//!   is no serial number, no property and no axis: any other selection reads
//!   as zeros, `size` 0 included. The space is 37 bytes long (the 8-byte
//!   header and the largest entry, the key bits); bytes past it read as all
//!   ones, and a write there does nothing.
//!
//!   As on QEMU, a read fills the device's copy of the space with the selected
//!   entry, and a write goes into that copy, whose first two bytes then are the
//!   selection: a driver that writes `select` alone keeps the `subsel` it last
//!   read (0 if the selection it read named nothing) or wrote. Once the driver
//!   has set `DRIVER_OK`, each write makes the device notify it of a
//!   configuration change (`VirtioCore::write_config`).
//! - Events: the `[[virtio_keyboard.input]]` entries of the config, in order,
//!   each what one QMP `input-send-event` command with one key event makes the
//!   device send: the key's `EV_KEY` event (value 1 when it goes down, 0 when
//!   it goes up), then `EV_SYN` `SYN_REPORT`. An entry arrives `delay` ticks
//!   of the machine's time (`clock.rs`) after the console has shown its `after`
//!   text since the previous entry arrived (`after` empty: from then on),
//!   however the kernel printed it (`console_output.rs`): as Tock's CI types a
//!   key once the kernel has printed a line. The text is looked for whenever a
//!   device is accessed or acts, and before the next basic block when the
//!   kernel prints through semihosting or `miri_write_to_stdout`. As
//!   on QEMU, the two events of an entry are lost if the driver has not set
//!   `DRIVER_OK` and the event queue up when it arrives, or if fewer than two
//!   of the buffers it made available are left: QEMU puts an event into a
//!   buffer the driver made available before, and does not keep it for later.
//! - The status queue: the device takes each buffer and returns it, with the
//!   number of bytes of the event it read (at most 8). An `EV_LED` event sets
//!   the keyboard's LEDs, which nothing shows, as on QEMU without a display;
//!   QEMU ignores any other event.
//!
//! The ring features, the queue sizes and the configuration space were
//! compared with QEMU's (`dev/qemu-reference/riscv-virtio-keyboard` and
//! `pci-virtio-keyboard`). Not modelled: QEMU's other virtio input devices
//! (mouse, tablet, multi-touch, host passthrough) and the `serial` property.

use std::collections::VecDeque;

use serde::Deserialize;

use super::console_output::{console_take, watch_console};
use super::guest::{guest_read, guest_write};
use super::virtio::{F_EVENT_IDX, F_INDIRECT_DESC, F_RING_RESET, F_VERSION_1, Queue, VirtioDevice};
use crate::*;

const DEVICE_ID_INPUT: u32 = 18;
const EVENTQ: usize = 0;
const STATUSQ: usize = 1;

const CFG_ID_NAME: u8 = 0x01;
const CFG_ID_DEVIDS: u8 = 0x03;
const CFG_EV_BITS: u8 = 0x11;
const EV_SYN: u16 = 0x00;
const EV_KEY: u16 = 0x01;
const EV_LED: u16 = 0x11;
const EV_REP: u16 = 0x14;
const SYN_REPORT: u16 = 0;
const BUS_VIRTUAL: u16 = 0x06;
const NAME: &[u8] = b"QEMU Virtio Keyboard\0";
/// The header of the configuration space: `select`, `subsel`, `size` and
/// five reserved bytes.
const HEADER: usize = 8;

/// QEMU's key names (`QKeyCode`, without `unmapped`) and the Linux key code
/// its virtio keyboard sends for each (`qemu_input_map_qcode_to_linux`,
/// generated from keycodemapdb f5772a6, the revision QEMU 10.2.1 uses), in the
/// order of `QKeyCode`.
#[rustfmt::skip]
pub const KEYS: &[(&str, u16)] = &[
    ("shift", 42), ("shift_r", 54), ("alt", 56), ("alt_r", 100), ("ctrl", 29), ("ctrl_r", 97),
    ("menu", 139), ("esc", 1), ("1", 2), ("2", 3), ("3", 4), ("4", 5), ("5", 6), ("6", 7), ("7", 8),
    ("8", 9), ("9", 10), ("0", 11), ("minus", 12), ("equal", 13), ("backspace", 14), ("tab", 15),
    ("q", 16), ("w", 17), ("e", 18), ("r", 19), ("t", 20), ("y", 21), ("u", 22), ("i", 23),
    ("o", 24), ("p", 25), ("bracket_left", 26), ("bracket_right", 27), ("ret", 28), ("a", 30),
    ("s", 31), ("d", 32), ("f", 33), ("g", 34), ("h", 35), ("j", 36), ("k", 37), ("l", 38),
    ("semicolon", 39), ("apostrophe", 40), ("grave_accent", 41), ("backslash", 43), ("z", 44),
    ("x", 45), ("c", 46), ("v", 47), ("b", 48), ("n", 49), ("m", 50), ("comma", 51), ("dot", 52),
    ("slash", 53), ("asterisk", 55), ("spc", 57), ("caps_lock", 58), ("f1", 59), ("f2", 60),
    ("f3", 61), ("f4", 62), ("f5", 63), ("f6", 64), ("f7", 65), ("f8", 66), ("f9", 67), ("f10", 68),
    ("num_lock", 69), ("scroll_lock", 70), ("kp_divide", 98), ("kp_multiply", 55),
    ("kp_subtract", 74), ("kp_add", 78), ("kp_enter", 96), ("kp_decimal", 83), ("sysrq", 99),
    ("kp_0", 82), ("kp_1", 79), ("kp_2", 80), ("kp_3", 81), ("kp_4", 75), ("kp_5", 76),
    ("kp_6", 77), ("kp_7", 71), ("kp_8", 72), ("kp_9", 73), ("less", 86), ("f11", 87), ("f12", 88),
    ("print", 99), ("home", 102), ("pgup", 104), ("pgdn", 109), ("end", 107), ("left", 105),
    ("up", 103), ("down", 108), ("right", 106), ("insert", 110), ("delete", 111), ("stop", 128),
    ("again", 129), ("props", 130), ("undo", 131), ("front", 132), ("copy", 133), ("open", 134),
    ("paste", 135), ("find", 136), ("cut", 137), ("lf", 101), ("help", 138), ("meta_l", 125),
    ("meta_r", 126), ("compose", 127), ("pause", 119), ("ro", 89), ("hiragana", 91), ("henkan", 92),
    ("yen", 124), ("muhenkan", 94), ("katakanahiragana", 93), ("kp_comma", 121), ("kp_equals", 117),
    ("power", 116), ("sleep", 142), ("wake", 143), ("audionext", 163), ("audioprev", 165),
    ("audiostop", 166), ("audioplay", 164), ("audiomute", 113), ("volumeup", 115),
    ("volumedown", 114), ("mediaselect", 226), ("mail", 155), ("calculator", 140),
    ("computer", 157), ("ac_home", 172), ("ac_back", 158), ("ac_forward", 159), ("ac_refresh", 173),
    ("ac_bookmarks", 156), ("lang1", 122), ("lang2", 123), ("f13", 183), ("f14", 184), ("f15", 185),
    ("f16", 186), ("f17", 187), ("f18", 188), ("f19", 189), ("f20", 190), ("f21", 191),
    ("f22", 192), ("f23", 193), ("f24", 194),
];

/// The Linux key code of QEMU's key name `name`.
pub fn key_code(name: &str) -> Option<u16> {
    KEYS.iter().find(|&&(key, _)| key == name).map(|&(_, code)| code)
}

/// `[[virtio_keyboard]]` in the KMiri config.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VirtioKeyboardConfigToml {
    /// The physical address of the register window, outside RAM.
    pub base_addr: u64,
    /// The interrupt line of the transport (`virtio_mmio.rs`), if connected.
    #[serde(default)]
    pub irq: Option<u32>,
    /// What is typed on the keyboard.
    #[serde(default)]
    pub input: Vec<VirtioKeyboardInputToml>,
}

/// `[[virtio_keyboard.input]]` (or `[[virtio_keyboard_pci.input]]`) in the
/// KMiri config: QEMU's key `key` goes down (`down = true`) or up, `delay`
/// ticks of the machine's time after the console has shown `after`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VirtioKeyboardInputToml {
    #[serde(default)]
    pub after: String,
    #[serde(default)]
    pub delay: u64,
    /// A name of QEMU's `QKeyCode`, as QMP's `input-send-event` takes it.
    pub key: String,
    pub down: bool,
}

/// The configuration entries as QEMU's `virtio_keyboard_init` makes them:
/// select, subsel and data.
fn entries() -> Vec<(u8, u8, Vec<u8>)> {
    let mut devids = Vec::new();
    for word in [BUS_VIRTUAL, 0x0627, 0x0001, 0x0001] {
        devids.extend_from_slice(&word.to_le_bytes());
    }
    let mut keys = Vec::new();
    for &(_, code) in KEYS {
        let byte = usize::from(code / 8);
        if keys.len() <= byte {
            keys.resize(byte + 1, 0);
        }
        keys[byte] |= 1 << (code % 8);
    }
    vec![
        (CFG_ID_NAME, 0, NAME.to_vec()),
        (CFG_ID_DEVIDS, 0, devids),
        (CFG_EV_BITS, EV_REP as u8, vec![0]),
        (CFG_EV_BITS, EV_LED as u8, vec![0b111]),
        (CFG_EV_BITS, EV_KEY as u8, keys),
    ]
}

/// An event of either queue: `le16 type`, `le16 code`, `le32 value`.
fn event(kind: u16, code: u16, value: u32) -> [u8; 8] {
    let mut bytes = [0u8; 8];
    bytes[..2].copy_from_slice(&kind.to_le_bytes());
    bytes[2..4].copy_from_slice(&code.to_le_bytes());
    bytes[4..].copy_from_slice(&value.to_le_bytes());
    bytes
}

/// An entry of the config's input, its key as a Linux key code.
struct Input {
    after: Vec<u8>,
    delay: u64,
    code: u16,
    down: bool,
}

pub struct VirtioKeyboard {
    entries: Vec<(u8, u8, Vec<u8>)>,
    /// The length of the configuration space (QEMU's `cfg_size`).
    len: usize,
    /// The selection (QEMU's `cfg_select` and `cfg_subsel`).
    select: u8,
    subsel: u8,
    /// The device's copy of the space (QEMU's `vdev->config`).
    copy: Vec<u8>,
    /// The entries of the input that have not arrived.
    input: VecDeque<Input>,
    /// The device's watch on the console (`console_output.rs`), if an entry
    /// waits for a text, and the end of what the console showed since the
    /// previous entry arrived that can still be the start of the next entry's
    /// text.
    watcher: Option<usize>,
    shown: Vec<u8>,
    /// When the next entry arrives, once its text was shown.
    due: Option<u64>,
    /// The events of each entry that arrived, for the event queue to take now.
    events: Vec<[[u8; 8]; 2]>,
}

impl VirtioKeyboard {
    /// A keyboard on which `input` is typed. The key names are checked with
    /// the config (`key_code`).
    pub fn new(input: &[VirtioKeyboardInputToml]) -> Self {
        let entries = entries();
        let len = HEADER + entries.iter().map(|(_, _, data)| data.len()).max().unwrap_or(0);
        let watcher = input.iter().any(|entry| !entry.after.is_empty()).then(watch_console);
        let input = input
            .iter()
            .map(|entry| {
                Input {
                    after: entry.after.as_bytes().to_vec(),
                    delay: entry.delay,
                    code: key_code(&entry.key).expect("the config check knows the key names"),
                    down: entry.down,
                }
            })
            .collect();
        VirtioKeyboard {
            entries,
            len,
            select: 0,
            subsel: 0,
            copy: vec![0; len],
            input,
            watcher,
            shown: Vec::new(),
            due: None,
            events: Vec::new(),
        }
    }

    /// The space as a read shows it (QEMU's `virtio_input_get_config`): the
    /// selected entry, or zeros.
    fn view(&self) -> Vec<u8> {
        let mut view = vec![0u8; self.len];
        if let Some((_, _, data)) = self
            .entries
            .iter()
            .find(|(select, subsel, _)| (*select, *subsel) == (self.select, self.subsel))
        {
            view[0] = self.select;
            view[1] = self.subsel;
            view[2] = data.len() as u8;
            view[HEADER..HEADER + data.len()].copy_from_slice(data);
        }
        view
    }

    /// What the console showed since the device last looked, kept while an
    /// entry waits.
    fn look_at_console(&mut self) {
        if let Some(watcher) = self.watcher {
            let bytes = console_take(watcher);
            if !self.input.is_empty() {
                self.shown.extend_from_slice(&bytes);
            }
        }
    }
}

impl VirtioDevice for VirtioKeyboard {
    fn device_id(&self) -> u32 {
        DEVICE_ID_INPUT
    }

    fn features(&self) -> u64 {
        F_VERSION_1 | F_INDIRECT_DESC | F_EVENT_IDX | F_RING_RESET
    }

    /// Accepting indirect descriptors or queue reset only allows the driver
    /// to use them; using one is reported (`Queue::pop`, the transport). The
    /// event index is the core's (`VirtioCore::act`).
    fn modelled_features(&self) -> u64 {
        F_VERSION_1 | F_INDIRECT_DESC | F_EVENT_IDX | F_RING_RESET
    }

    fn queue_sizes(&self) -> &'static [u32] {
        &[64, 64]
    }

    fn read_config(&self, offset: u64, size: u64) -> u64 {
        let space = self.config_space();
        let mut value = 0u64;
        for i in (0..size.min(8) as usize).rev() {
            value = value << 8 | u64::from(space.get(offset as usize + i).copied().unwrap_or(0xff));
        }
        value
    }

    /// The selected entry, then all ones.
    fn config_space(&self) -> Vec<u8> {
        let mut space = self.view();
        space.resize(0x100, 0xff);
        space
    }

    /// QEMU's `virtio_config_modern_read*`: an access inside the space fills
    /// the copy and reads it; one that does not fit in it reads all ones.
    fn config_read(&mut self, offset: u64, size: u64) -> Option<u64> {
        if offset + size > self.len as u64 {
            return Some(u64::MAX >> (64 - 8 * size.min(8)));
        }
        self.copy = self.view();
        Some(self.read_config(offset, size))
    }

    /// QEMU's `virtio_config_modern_write*` and `virtio_input_set_config`:
    /// the write goes into the copy, whose first two bytes become the
    /// selection.
    fn write_config(&mut self, offset: u64, data: &[u8]) -> bool {
        let offset = offset as usize;
        if offset + data.len() > self.len {
            return false;
        }
        self.copy[offset..offset + data.len()].copy_from_slice(data);
        self.select = self.copy[0];
        self.subsel = self.copy[1];
        true
    }

    /// The selection and the copy stay, as on QEMU (`virtio_input_reset`
    /// only stops the input).
    fn reset(&mut self) {
        self.events.clear();
    }

    fn next_input(&self) -> Option<u64> {
        self.due
    }

    fn arrive(&mut self, now: u64, ready: &dyn Fn(usize) -> bool) -> Option<usize> {
        self.look_at_console();
        while let Some(next) = self.input.front() {
            if self.due.is_none() {
                let found = next.after.is_empty()
                    || self.shown.windows(next.after.len()).any(|window| window == &next.after[..]);
                if !found {
                    // Only the end can still be the start of the text.
                    let keep = next.after.len().saturating_sub(1).min(self.shown.len());
                    self.shown.drain(..self.shown.len() - keep);
                    break;
                }
                self.due = Some(now.saturating_add(next.delay));
            }
            if self.due.is_some_and(|due| due > now) {
                break;
            }
            let Input { code, down, .. } = self.input.pop_front().unwrap();
            self.due = None;
            self.shown.clear();
            if ready(EVENTQ) {
                self.events
                    .push([event(EV_KEY, code, u32::from(down)), event(EV_SYN, SYN_REPORT, 0)]);
            }
        }
        (!self.events.is_empty()).then_some(EVENTQ)
    }

    fn notify<'tcx>(
        &mut self,
        this: &mut MiriInterpCx<'tcx>,
        index: usize,
        queue: &mut Queue,
    ) -> InterpResult<'tcx> {
        match index {
            // QEMU's `virtio_input_send`, for each entry: both events, or none.
            EVENTQ =>
                for events in std::mem::take(&mut self.events) {
                    if usize::from(queue.available(this)?) < events.len() {
                        continue;
                    }
                    for event in events {
                        let Some(chain) = queue.pop(this)? else { break };
                        let mut written = 0;
                        for desc in &chain.writable {
                            let part = (desc.len as usize).min(event.len() - written);
                            if part == 0 {
                                break;
                            }
                            guest_write(this, desc.addr, &event[written..written + part])?;
                            written += part;
                        }
                        queue.push(this, chain.head, written as u32)?;
                    }
                },
            // QEMU's `virtio_input_handle_sts`: the device reads the event (the
            // LEDs it may set show nowhere) and returns the buffer.
            STATUSQ =>
                while let Some(chain) = queue.pop(this)? {
                    let mut read = 0;
                    for desc in &chain.readable {
                        let part = (desc.len as usize).min(8 - read);
                        if part == 0 {
                            break;
                        }
                        guest_read(this, desc.addr, part)?;
                        read += part;
                    }
                    queue.push(this, chain.head, read as u32)?;
                },
            _ => {}
        }
        interp_ok(())
    }
}
