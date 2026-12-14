//@compile-flags: -Zkmiri-toml=dev/test_utils/rtc.toml -Zmiri-permissive-provenance

//! The real-time clock and CMOS memory of `[rtc]` at ports 0x70 and 0x71, as
//! QEMU's, here with q35's ACPI tables and `base` 1 700 000 000 (2023-11-14
//! 22:13:20 UTC). Its registers start as QEMU leaves them, its memory holds
//! the RAM size and q35's boot order and equipment, and the FADT names its
//! century byte. The clock counts the machine time: setting it with SET, the
//! update-ended, alarm and periodic interrupts on ISA IRQ 8, UIP before an
//! update and the half second after a divider reset are as QEMU computes
//! them.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/rtc.rs"]
mod rtc;
#[path = "../../../dev/test_utils/ioapic_route.rs"]
mod ioapic_route;

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use ioapic_route::ioapic_route;
use rtc::*;
use utils::*;

unsafe extern "Rust" {
    fn kern_miri_acpi_rsdp() -> usize;
}

const VECTOR: u8 = 0x38;
static RUNS: AtomicUsize = AtomicUsize::new(0);
/// When the last interrupt came.
static AT: AtomicU64 = AtomicU64::new(0);

extern "Rust" fn entry(vector: u8) {
    assert_eq!(vector, VECTOR);
    AT.store(tsc(), Ordering::SeqCst);
    RUNS.fetch_add(1, Ordering::SeqCst);
}

/// Halts until the clock's next interrupt; gives register C, whose read
/// acknowledges it, and when the interrupt came.
fn wait() -> (u8, u64) {
    let runs = RUNS.load(Ordering::SeqCst);
    irq::halt();
    assert!(RUNS.load(Ordering::SeqCst) > runs);
    (read(REG_C), AT.load(Ordering::SeqCst))
}

fn table(paddr: usize, len: usize) -> &'static [u8] {
    unsafe { std::slice::from_raw_parts(at(LINEAR + paddr), len) }
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn main() {
    unsafe { prepare_paging() };
    irq::register_entry(entry);
    ioapic_route(8, VECTOR);

    // q35's FADT with an RTC: the century at CMOS byte 0x32, the flag RTC_S4,
    // and boot flags that no longer say there is no CMOS RTC.
    let rsdt = table(u32_at(table(unsafe { kern_miri_acpi_rsdp() }, 20), 16) as usize, 40);
    let fadt = table(u32_at(rsdt, 36) as usize, 244);
    assert_eq!(&fadt[..4], b"FACP");
    assert_eq!(fadt[108], CENTURY, "CENTURY");
    assert_eq!(u16::from_le_bytes([fadt[109], fadt[110]]), 1 << 2, "no VGA");
    assert_eq!(
        u32_at(fadt, 112),
        1 << 0 | 1 << 2 | 1 << 5 | 1 << 7 | 1 << 10 | 1 << 15,
        "WBINVD, PROC_C1, SLP_BUTTON, RTC_S4, RESET_REG_SUP, USE_PLATFORM_CLOCK"
    );

    // The index port reads as 0xff. Registers A to D as QEMU resets them and
    // SeaBIOS leaves them: divider 2 and rate 6; 24 hours; no flags; valid
    // RAM and time.
    assert_eq!(inb(INDEX), 0xff);
    assert_eq!([REG_A, REG_B, REG_C, REG_D].map(read), [0x26, 0x02, 0, 0x80]);
    // 2023-11-14 22:13:20, a Tuesday (3), in BCD; IBM's century byte gives
    // the century.
    assert_eq!(TIME.map(read), [0x20, 0x13, 0x22, 0x03, 0x14, 0x11, 0x23, 0x20]);
    assert_eq!(read(IBM_CENTURY), 0x20);

    // The memory as QEMU leaves it for 128 MiB of RAM and one CPU: 640 KiB of
    // base memory; the extended memory, 127 MiB, capped at 0xffff KiB; 1792
    // blocks of 64 KiB from 16 MiB; none above 4 GiB; no CPU besides the
    // first. Then q35's boot order (disk, floppy, CD-ROM) and equipment (an
    // FPU and a PS/2 mouse).
    let memory = [0x15, 0x16, 0x17, 0x18, 0x30, 0x31, 0x34, 0x35, 0x5b, 0x5c, 0x5d, 0x5f];
    assert_eq!(memory.map(read), [0x80, 0x02, 0xff, 0xff, 0xff, 0xff, 0x00, 0x07, 0, 0, 0, 0]);
    assert_eq!([0x3d, 0x38, 0x14].map(read), [0x12, 0x30, 0x06]);
    // The other bytes are memory; bit 7 of the index (a PC chipset's NMI
    // mask) is dropped. Registers C and D ignore writes.
    write(0x40, 0x5a);
    write(0x80 | 0x41, 0xa5);
    assert_eq!([0x40, 0x41].map(read), [0x5a, 0xa5]);
    write(REG_C, 0xff);
    write(REG_D, 0);
    assert_eq!([REG_C, REG_D].map(read), [0, 0x80]);

    // Binary with DM; without 24H, 12 hours, bit 7 for the afternoon.
    write(REG_B, DM | H24);
    assert_eq!([SECONDS, HOURS, YEAR, CENTURY].map(read), [20, 22, 23, 20]);
    write(REG_B, DM);
    assert_eq!(read(HOURS), 0x80 | 10);
    write(REG_B, 0);
    assert_eq!(read(HOURS), 0x80 | 0x10);

    // With SET the clock stops and the kernel writes the time, 1999-12-31
    // 23:59:58, the century through IBM's byte; clearing SET starts the clock
    // from it.
    write(REG_B, SET | H24);
    let time = [
        (SECONDS, 0x58),
        (MINUTES, 0x59),
        (HOURS, 0x23),
        (DAY_OF_WEEK, 0x06),
        (DAY_OF_MONTH, 0x31),
        (MONTH, 0x12),
        (YEAR, 0x99),
        (IBM_CENTURY, 0x19),
    ];
    for (index, value) in time {
        write(index, value);
    }
    write(REG_B, H24);
    assert_eq!(TIME.map(read), [0x58, 0x59, 0x23, 0x06, 0x31, 0x12, 0x99, 0x19]);

    // Update-ended interrupts, one a second, on pin 8, into 2000-01-01, a
    // Saturday (7), which the alarm bytes (00:00:00) match: AF too.
    write(REG_B, UIE | H24);
    let (c, t1) = wait();
    assert_eq!((c, read(SECONDS)), (IRQF | UF, 0x59));
    let (c, t2) = wait();
    assert_eq!(c, IRQF | AF | UF);
    assert!((t2 - t1).abs_diff(1_000_000_000) < 1_000);
    assert_eq!(TIME.map(read), [0x00, 0x00, 0x00, 0x07, 0x01, 0x01, 0x00, 0x20]);

    // The alarm at 00:00:03, with only its interrupt enabled: the updates
    // before it set UF and raise nothing.
    write(SECONDS_ALARM, 0x03);
    write(REG_B, AIE | H24);
    let (c, t3) = wait();
    assert_eq!((c, read(SECONDS)), (IRQF | AF | UF, 0x03));
    assert!((t3 - t2).abs_diff(3_000_000_000) < 1_000);
    // An alarm byte of 0xc0 to 0xff matches any value: with all three, the
    // alarm comes at the next update.
    for index in [SECONDS_ALARM, MINUTES_ALARM, HOURS_ALARM] {
        write(index, 0xff);
    }
    let (c, t4) = wait();
    assert_eq!((c, read(SECONDS)), (IRQF | AF | UF, 0x04));
    assert!((t4 - t3).abs_diff(1_000_000_000) < 1_000);
    for index in [SECONDS_ALARM, MINUTES_ALARM, HOURS_ALARM] {
        write(index, 0);
    }

    // Periodic interrupts at rate 6, register A's: every 32 cycles of the
    // 32.768 kHz time base, 976 562.5 ns.
    write(REG_B, PIE | H24);
    let (c, t5) = wait();
    assert_eq!(c & (IRQF | PF), IRQF | PF);
    let (c, t6) = wait();
    assert_eq!(c & (IRQF | PF), IRQF | PF);
    assert!((t6 - t5).abs_diff(976_562) < 100);

    // UIP reads as set in the last 244 µs before an update (8 cycles of the
    // time base), and stays set until the update clears it. From an update,
    // periodic interrupts at rates 15 to 5 (periods from 0.5 s halving to
    // 488 µs, each counted from the interrupt before) come to 32 752 cycles
    // later, 488 µs before the next update; at rate 3 (122 µs) one then
    // comes while UIP is set.
    write(REG_B, UIE | H24);
    let (_, update) = wait();
    write(REG_A, 0x2f);
    write(REG_B, PIE | H24);
    for rate in (5..15).rev() {
        let (c, _) = wait();
        assert_eq!((c & UF, read(REG_A) & UIP), (0, 0));
        write(REG_A, 0x20 | rate);
    }
    let (c, t) = wait();
    assert_eq!((c & UF, read(REG_A) & UIP), (0, 0));
    assert!((450_000..530_000).contains(&(update + 1_000_000_000 - t)));
    write(REG_A, 0x23);
    let mut uip = None;
    for _ in 0..4 {
        let (c, _) = wait();
        assert_eq!(c & UF, 0);
        let now = tsc();
        if read(REG_A) & UIP != 0 {
            uip = Some(now);
            break;
        }
    }
    let uip = uip.expect("UIP before the update");
    let sec = read(SECONDS);
    write(REG_B, PIE | UIE | H24);
    let updated = loop {
        let (c, t) = wait();
        if c & UF != 0 {
            break t;
        }
        assert_eq!(read(REG_A) & UIP, UIP);
    };
    assert!(updated - uip < 245_000);
    assert!((updated - update).abs_diff(1_000_000_000) < 1_000);
    assert_eq!((read(SECONDS), read(REG_A) & UIP), (next_second(sec), 0));

    // Holding the divider in reset (divider 7) stops the clock and its
    // updates; the periodic interrupt, here at rate 15 (2 Hz), goes on, as
    // on QEMU. When the reset ends, the first update comes half a second
    // later.
    write(REG_B, H24);
    write(REG_A, 0x7f);
    read(REG_C);
    let sec = read(SECONDS);
    write(REG_B, PIE | H24);
    for _ in 0..3 {
        assert_eq!(wait().0, IRQF | PF);
    }
    assert_eq!(read(SECONDS), sec);
    write(REG_B, UIE | H24);
    write(REG_A, 0x26);
    let start = tsc();
    let (c, t) = wait();
    assert_eq!((c, read(SECONDS)), (IRQF | UF, next_second(sec)));
    assert!((t - start).abs_diff(500_000_000) < 1_000);
}
