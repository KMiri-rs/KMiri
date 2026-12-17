//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-keyboard.toml -Zmiri-permissive-provenance

//! A virtio keyboard as QEMU's `virtio-keyboard-device`: the configuration a
//! driver queries, the keys of the config arriving once the UART has shown
//! their text, or once the kernel has printed it itself, an entry lost for want
//! of buffers, and the status queue.

#[path = "../../../dev/test_utils/virtio_console.rs"]
mod utils;

use std::hint::spin_loop;

use utils::*;

unsafe extern "Rust" {
    /// Where a kernel prints by itself under KMiri (as OSTD's `early_print`
    /// does), seen by no device.
    fn miri_write_to_stdout(bytes: &[u8]);
}

const INPUT: u32 = 18;
const EVENTQ: usize = 0;
const STATUSQ: usize = 1;
const UART: usize = 0x1000_0000;
const NAME: &[u8] = b"QEMU Virtio Keyboard\0";

/// Selects an entry the way drivers do: `select`, then `subsel`.
unsafe fn select(select: u8, subsel: u8) {
    unsafe {
        reg_write(CONFIG, 1, select.into());
        reg_write(CONFIG + 1, 1, subsel.into());
    }
}

/// The data of the selected entry, `size` bytes of it.
unsafe fn entry() -> Vec<u8> {
    let size = unsafe { reg_read(CONFIG + 2, 1) } as usize;
    (0..size).map(|i| unsafe { reg_read(CONFIG + 8 + i, 1) } as u8).collect()
}

unsafe fn print(text: &[u8]) {
    for &byte in text {
        unsafe { kern_miri_mmio_write(at(LINEAR + UART), 1, byte.into()) };
    }
}

/// The event at physical address `addr`: type, code and value.
unsafe fn event(addr: usize) -> (u16, u16, u32) {
    let bytes = unsafe { get(addr, 8) };
    (
        u16::from_le_bytes([bytes[0], bytes[1]]),
        u16::from_le_bytes([bytes[2], bytes[3]]),
        u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]),
    )
}

fn main() {
    unsafe {
        init_queues(INPUT, F_VERSION_1, &[EVENTQ, STATUSQ]);
        for queue in [EVENTQ, STATUSQ] {
            reg_write(0x030, 4, queue as u32);
            assert_eq!(reg_read(0x034, 4), 1024, "QueueNumMax, as QEMU's transport has it");
        }

        // The entries QEMU's keyboard has. Once the driver has set
        // DRIVER_OK, each write to the space notifies a configuration change.
        let generation = reg_read(0x0fc, 4);
        select(1, 0);
        assert_eq!(entry(), NAME);
        assert_eq!(reg_read(0x060, 4), 3, "InterruptStatus");
        assert_eq!(reg_read(0x0fc, 4), generation + 2, "ConfigGeneration");
        reg_write(0x064, 4, 3);
        select(3, 0);
        assert_eq!(entry(), [6, 0, 0x27, 6, 1, 0, 1, 0], "bus, vendor, product, version");
        select(0x11, 0x14);
        assert_eq!(entry(), [0], "EV_REP");
        select(0x11, 0x11);
        assert_eq!(entry(), [7], "EV_LED");
        select(0x11, 1);
        let keys = entry();
        assert_eq!(keys.len(), 29, "EV_KEY up to KEY_MEDIA");
        assert_eq!(keys[103 / 8] & 1 << (103 % 8), 1 << (103 % 8), "KEY_UP");
        assert_eq!(keys[84 / 8] & 1 << (84 % 8), 0, "no key 84");
        for (select_, subsel) in [(0, 0), (2, 0), (0x10, 0), (0x11, 2), (0x12, 0)] {
            select(select_, subsel);
            assert_eq!(reg_read(CONFIG + 2, 1), 0, "nothing at {select_:#x}/{subsel:#x}");
            assert_eq!(reg_read(CONFIG, 2), 0, "nor a selection");
        }

        // A read fills the device's copy of the space: after one that showed
        // nothing, writing `select` alone selects subsel 0 again...
        select(0x11, 5);
        assert_eq!(reg_read(CONFIG + 2, 1), 0);
        reg_write(CONFIG, 1, 1);
        assert_eq!(entry(), NAME);
        // ... but without the read, the subsel written stays.
        select(0x11, 5);
        reg_write(CONFIG, 1, 1);
        assert_eq!(reg_read(CONFIG + 2, 1), 0);

        // Past the 37 bytes of the space: all ones, and writes do nothing.
        select(0x11, 1);
        assert_eq!(reg_read(CONFIG + 36, 1), u32::from(keys[28]));
        assert_eq!(reg_read(CONFIG + 37, 1), 0xff);
        assert_eq!(reg_read(CONFIG + 36, 2), 0xffff);
        reg_write(0x064, 4, 3);
        reg_write(CONFIG + 40, 1, 1);
        assert_eq!(reg_read(0x060, 4), 0, "no configuration change");
        assert_eq!(entry(), keys);

        // The keys arrive once the UART has shown "press a key\n": down and
        // up, each followed by SYN_REPORT, into four buffers.
        for index in 0..4 {
            offer(EVENTQ, index, BUFFERS + 0x100 + 8 * index, 8, true, EVENTQ);
        }
        print(b"press a key\n");
        while used_idx(EVENTQ) < 4 {
            spin_loop();
        }
        let expected = [(1, 103, 1), (0, 0, 0), (1, 103, 0), (0, 0, 0)];
        for (slot, expected) in expected.into_iter().enumerate() {
            assert_eq!(used(EVENTQ, slot), (slot as u32, 8));
            assert_eq!(event(BUFFERS + 0x100 + 8 * slot), expected);
        }

        // With one buffer left, the next key's two events are lost: QEMU does
        // not keep them for later.
        offer(EVENTQ, 0, BUFFERS + 0x200, 8, true, EVENTQ);
        print(b"one buffer\n");
        reg_read(0x070, 4);
        assert_eq!(used_idx(EVENTQ), 4);
        offer(EVENTQ, 1, BUFFERS + 0x208, 8, true, EVENTQ);
        print(b"two buffers\n");
        while used_idx(EVENTQ) < 6 {
            spin_loop();
        }
        assert_eq!(event(BUFFERS + 0x200), (1, 30, 0), "KEY_A up");
        assert_eq!(event(BUFFERS + 0x208), (0, 0, 0));

        // Text that the kernel prints by itself, while the driver only polls
        // memory: the key arrives before the next basic block all the same.
        offer(EVENTQ, 2, BUFFERS + 0x210, 8, true, EVENTQ);
        offer(EVENTQ, 3, BUFFERS + 0x218, 8, true, EVENTQ);
        miri_write_to_stdout(b"printed by the kernel\n");
        let mut polls = 0;
        while used_idx(EVENTQ) < 8 {
            polls += 1;
            assert!(polls < 1000, "the key did not arrive");
            spin_loop();
        }
        assert_eq!(event(BUFFERS + 0x210), (1, 48, 1), "KEY_B down");
        assert_eq!(event(BUFFERS + 0x218), (0, 0, 0));

        // The status queue: the device reads the event (at most 8 bytes) and
        // returns the buffer. EV_LED, LED_CAPSL on.
        put(BUFFERS + 0x300, &[0x11, 0, 1, 0, 1, 0, 0, 0]);
        offer(STATUSQ, 0, BUFFERS + 0x300, 8, false, STATUSQ);
        assert_eq!(used_idx(STATUSQ), 1);
        assert_eq!(used(STATUSQ, 0), (0, 8));
        offer(STATUSQ, 1, BUFFERS + 0x300, 16, false, STATUSQ);
        assert_eq!(used(STATUSQ, 1), (1, 8));

        // A reset keeps the selection and the configuration generation; before
        // DRIVER_OK, a write notifies nothing. (The transport takes writes to
        // the space once the driver has set DRIVER.)
        let generation = reg_read(0x0fc, 4);
        reg_write(0x070, 4, 0);
        assert_eq!(reg_read(0x0fc, 4), generation);
        assert_eq!(entry(), keys);
        reg_write(0x070, 4, 1);
        reg_write(0x070, 4, 1 | 2);
        select(1, 0);
        assert_eq!(reg_read(0x060, 4), 0);
        assert_eq!(reg_read(0x0fc, 4), generation);
        assert_eq!(entry(), NAME);
    }
}
