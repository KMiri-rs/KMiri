//@compile-flags: -Zkmiri-toml=dev/test_utils/qemu-ref-riscv.toml -Zmiri-permissive-provenance

//! The interrupts of QEMU's RISC-V `virt` machine as hart 0 takes them: the
//! CLINT's timer (as the machine starts, set ahead, set in the past, masked)
//! and software interrupt, the PLIC's external interrupt for the UART (source
//! 10), also after the UART let its line fall again, and the order of the
//! three when all are pending.
//!
//! The same accesses as `dev/qemu-reference/riscv-interrupts/riscv-interrupts_guest.c`
//! makes on QEMU; the expected output is what that guest printed there.

#[path = "../../../dev/test_utils/qemu_ref.rs"]
mod qemu_ref;
#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

use std::ptr::{read_volatile, write_volatile};
use std::sync::atomic::{AtomicU32, Ordering};

use qemu_ref::*;

const CLINT: usize = 0x200_0000;
const MSIP: usize = CLINT;
const MTIMECMP: usize = CLINT + 0x4000;
const MTIME: usize = CLINT + 0xbff8;
const PLIC: usize = 0xc00_0000;
const PLIC_PRIORITY_10: usize = PLIC + 4 * 10;
const PLIC_ENABLE: usize = PLIC + 0x2000;
const PLIC_CLAIM: usize = PLIC + 0x20_0004;
const UART_IER: usize = 0x1000_0001;

const SOFTWARE: u8 = 3;
const TIMER: u8 = 7;
const EXTERNAL: u8 = 11;

/// How many interrupts of each kind were taken, the source the last claim
/// returned, and the vectors in the order taken, a hex digit each.
static TIMERS: AtomicU32 = AtomicU32::new(0);
static SOFTWARES: AtomicU32 = AtomicU32::new(0);
static EXTERNALS: AtomicU32 = AtomicU32::new(0);
static CLAIMED: AtomicU32 = AtomicU32::new(0);
static ORDER: AtomicU32 = AtomicU32::new(0);

fn set_mtimecmp(value: u64) {
    unsafe { write_volatile(MTIMECMP as *mut u64, value) }
}

fn mtime() -> u64 {
    unsafe { read_volatile(MTIME as *const u64) }
}

/// Each handler takes away what raised its interrupt.
extern "Rust" fn entry(vector: u8) {
    ORDER.store(ORDER.load(Ordering::SeqCst) * 16 + u32::from(vector), Ordering::SeqCst);
    match vector {
        TIMER => {
            TIMERS.fetch_add(1, Ordering::SeqCst);
            set_mtimecmp(u64::MAX);
        }
        SOFTWARE => {
            SOFTWARES.fetch_add(1, Ordering::SeqCst);
            wr32(MSIP, 0);
        }
        EXTERNAL => {
            EXTERNALS.fetch_add(1, Ordering::SeqCst);
            let claimed = rd32(PLIC_CLAIM);
            CLAIMED.store(claimed, Ordering::SeqCst);
            wr8(UART_IER, 0);
            wr32(PLIC_CLAIM, claimed);
        }
        _ => panic!("vector {vector}"),
    }
}

/// Interrupts on for `ticks` of the timer, then off.
fn run(ticks: u64) {
    let start = mtime();
    irq::enable();
    while mtime() - start < ticks {
        std::hint::black_box(());
    }
    irq::disable();
}

fn reset_counts() {
    for count in [&TIMERS, &SOFTWARES, &EXTERNALS, &CLAIMED, &ORDER] {
        count.store(0, Ordering::SeqCst);
    }
}

fn main() {
    irq::register_entry(entry);

    // As the machine starts, before anything has written the compare register.
    run(1000);
    line("timer.at-start", TIMERS.load(Ordering::SeqCst));

    // The compare register 1 ms ahead (10 000 ticks): after 0.5 ms, after 2 ms.
    reset_counts();
    set_mtimecmp(mtime() + 10000);
    run(5000);
    line("timer.1ms.after-0.5ms", TIMERS.load(Ordering::SeqCst));
    run(15000);
    line("timer.1ms.after-2ms", TIMERS.load(Ordering::SeqCst));

    // The compare register behind the time.
    reset_counts();
    set_mtimecmp(mtime() - 1);
    run(1000);
    line("timer.behind", TIMERS.load(Ordering::SeqCst));

    // Masked (its bit of `mie` clear), then unmasked.
    reset_counts();
    irq::set_source_enabled(TIMER, false);
    set_mtimecmp(0);
    run(1000);
    line("timer.masked", TIMERS.load(Ordering::SeqCst));
    irq::set_source_enabled(TIMER, true);
    run(1000);
    line("timer.unmasked", TIMERS.load(Ordering::SeqCst));

    // The software interrupt.
    reset_counts();
    wr32(MSIP, 1);
    run(1000);
    line("software", SOFTWARES.load(Ordering::SeqCst));

    // The external interrupt: the UART raises its line ("transmit holding
    // register empty", enabled); source 10 has a priority and is enabled.
    reset_counts();
    wr32(PLIC_PRIORITY_10, 1);
    wr32(PLIC_ENABLE, 1 << 10);
    wr8(UART_IER, 2);
    run(1000);
    line("external", EXTERNALS.load(Ordering::SeqCst));
    line("external.claimed", CLAIMED.load(Ordering::SeqCst));

    // The UART raises its line and lets it fall again before interrupts are on.
    reset_counts();
    wr8(UART_IER, 2);
    wr8(UART_IER, 0);
    run(1000);
    line("external.raised-and-dropped", EXTERNALS.load(Ordering::SeqCst));
    line("external.raised-and-dropped.claimed", CLAIMED.load(Ordering::SeqCst));

    // All three at once: the order in which they are taken.
    reset_counts();
    set_mtimecmp(0);
    wr32(MSIP, 1);
    wr8(UART_IER, 2);
    run(1000);
    line("order", ORDER.load(Ordering::SeqCst));

    wr32(PLIC_ENABLE, 0);
    wr32(PLIC_PRIORITY_10, 0);
    eprintln!("done");
}
