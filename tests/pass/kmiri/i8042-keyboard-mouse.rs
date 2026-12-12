//@compile-flags: -Zkmiri-toml=dev/test_utils/i8042.toml -Zmiri-permissive-provenance

//! The i8042 keyboard controller of `[i8042]` at ports 0x60 and 0x64, with a
//! PS/2 keyboard and mouse, as QEMU's, in the state SeaBIOS leaves it in:
//!
//! - The controller answers its commands through the output buffer: the mode
//!   byte (0x61), the self-test (0x55), the interface tests (0).
//! - The keyboard answers what is sent to it: echo, its ID (translated),
//!   reset (acknowledge, then self-test passed). The mouse answers what the
//!   controller forwards to it, and its bytes are marked in the status.
//! - With the output buffer empty, a read returns the byte read last.
//! - While the mode byte enables it, a byte of the keyboard in the output
//!   buffer asserts ISA IRQ 1, and one of the mouse ISA IRQ 12: one interrupt
//!   per byte, the next when the byte before it was read.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/i8042.rs"]
mod i8042;
#[path = "../../../dev/test_utils/ioapic_route.rs"]
mod ioapic_route;

use std::hint::spin_loop;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use i8042::*;
use ioapic_route::ioapic_route;

const KBD: u8 = 0x31;
const MOUSE: u8 = 0x3c;

/// What each interrupt found: the vector, the status and the byte.
static LOG: [AtomicU32; 5] = [const { AtomicU32::new(0) }; 5];
static COUNT: AtomicUsize = AtomicUsize::new(0);

extern "Rust" fn entry(vector: u8) {
    let found = u32::from(vector) << 16 | u32::from(status()) << 8 | u32::from(data());
    LOG[COUNT.fetch_add(1, Ordering::SeqCst)].store(found, Ordering::SeqCst);
}

fn count() -> usize {
    COUNT.load(Ordering::SeqCst)
}

fn found(i: usize) -> (u8, u8, u8) {
    let found = LOG[i].load(Ordering::SeqCst);
    ((found >> 16) as u8, (found >> 8) as u8, found as u8)
}

fn main() {
    unsafe { utils::prepare_paging() };

    // As SeaBIOS leaves it: nothing pending, the keyboard's last answer.
    assert_eq!(status(), IDLE);
    assert_eq!(data(), 0xfa);

    // The controller's answers.
    command(0x20);
    assert_eq!(status(), IDLE | OBF);
    assert_eq!(data(), 0x61, "keyboard interrupts, mouse disabled, translation");
    assert_eq!(status(), IDLE);
    for (test, answer) in [(0xaa, 0x55), (0xab, 0), (0xa9, 0)] {
        command(test);
        assert_eq!(data(), answer);
    }
    set_mode(0x60);
    command(0x20);
    assert_eq!(data(), 0x60);

    // The keyboard's answers, polled.
    send(0xee);
    assert_eq!(status(), IDLE | OBF);
    assert_eq!(data(), 0xee, "echo");
    send(0xf2);
    assert_eq!([data(), data(), data()], [0xfa, 0xab, 0x41], "the ID, translated");
    assert_eq!(status(), IDLE);
    assert_eq!(data(), 0x41, "the byte read last");
    send(0xff);
    assert_eq!([data(), data()], [0xfa, 0xaa], "reset");

    // The mouse's answers, polled.
    send_mouse(0xf2);
    assert_eq!(status(), IDLE | OBF | MOUSE_OBF);
    assert_eq!([data(), data()], [0xfa, 0x00], "a standard mouse");
    assert_eq!(status(), IDLE);

    // With interrupts.
    irq::register_entry(entry);
    ioapic_route(1, KBD);
    ioapic_route(12, MOUSE);
    set_mode(0x43);
    let guard = irq::IrqGuard::new();
    send(0xee);
    assert_eq!(count(), 0);
    drop(guard);
    assert_eq!(count(), 1);
    assert_eq!(found(0), (KBD, IDLE | OBF, 0xee));

    send(0xff);
    while count() < 3 {
        spin_loop();
    }
    assert_eq!([found(1), found(2)], [(KBD, IDLE | OBF, 0xfa), (KBD, IDLE | OBF, 0xaa)]);

    send_mouse(0xf2);
    while count() < 5 {
        spin_loop();
    }
    let mouse = IDLE | OBF | MOUSE_OBF;
    assert_eq!([found(3), found(4)], [(MOUSE, mouse, 0xfa), (MOUSE, mouse, 0x00)]);
    assert_eq!(status(), IDLE);
}
