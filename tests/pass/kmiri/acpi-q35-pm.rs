//@compile-flags: -Zkmiri-toml=dev/test_utils/acpi-q35.toml -Zmiri-permissive-provenance

//! With `[acpi] hardware_reduced = false` the machine has the ACPI fixed
//! hardware of QEMU's q35 machine (see acpi-q35-tables), as QEMU has it after
//! SeaBIOS:
//!
//! - The PM timer at port 0x608 counts the machine time at 3.579545 MHz in
//!   24 bits: over a stretch of time measured with the HPET (100 MHz), it
//!   advances by as many ticks, give or take one. It ignores writes.
//! - PM1 status at 0x600: the timer status bit is set at first, and writing 1
//!   clears it. PM1 enable at 0x602 keeps what is written (but see
//!   acpi-pm-timer-interrupt).
//! - PM1 control at 0x604 starts at 0. The ACPI enable value (2) written to
//!   the SMI command port 0xb2 sets SCI_EN, the disable value (3) clears it,
//!   and the port reads what was written last; so does 0xb3. PM1 control
//!   keeps what is written without SLP_EN, and SLP_EN with a sleep type that
//!   the DSDT does not give does nothing.
//! - GPE0 at 0x620: the 8 status bytes read 0, also after ones are written;
//!   the 8 enable bytes keep what is written, in accesses of 1, 2 or 4 bytes.
//! - Reset control at 0xcf9 starts at 0 and keeps bits 1 and 3 of a write
//!   without bit 2 (but see acpi-pm-reset). A 4-byte access at 0xcf8, which
//!   covers it, goes whole to the PCI configuration address register.
//! - The sleep type of `\_S5` (0) with SLP_EN in PM1 control turns the
//!   machine off: the run ends there with exit code 0.

#[path = "../../../dev/test_utils/hpet.rs"]
mod hpet;
#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use std::hint::black_box;

unsafe extern "Rust" {
    fn kern_miri_port_read(port: u16, size: usize) -> u32;
    fn kern_miri_port_write(port: u16, size: usize, value: u32);
}

const PM1_STS: u16 = 0x600;
const PM1_EN: u16 = 0x602;
const PM1_CNT: u16 = 0x604;
const PM_TMR: u16 = 0x608;
const GPE0_STS: u16 = 0x620;
const GPE0_EN: u16 = 0x628;
const SMI_CMD: u16 = 0xb2;
const APM_STS: u16 = 0xb3;
const RST_CNT: u16 = 0xcf9;
const PCI_CONFIG_ADDRESS: u16 = 0xcf8;
const PCI_CONFIG_DATA: u16 = 0xcfc;
const SCI_EN: u32 = 1 << 0;
const SLP_TYP: u32 = 7 << 10;
const SLP_EN: u32 = 1 << 13;

fn rd(port: u16, size: usize) -> u32 {
    unsafe { kern_miri_port_read(port, size) }
}

fn wr(port: u16, size: usize, value: u32) {
    unsafe { kern_miri_port_write(port, size, value) }
}

fn main() {
    unsafe { utils::prepare_paging() };

    hpet::write(hpet::CONFIG, hpet::ENABLE);
    let (pm0, hpet0) = (rd(PM_TMR, 4), hpet::read(hpet::COUNTER));
    for i in 0..50_000 {
        black_box(i);
    }
    let (pm1, hpet1) = (rd(PM_TMR, 4), hpet::read(hpet::COUNTER));
    assert!(pm0 < 1 << 24 && pm1 < 1 << 24, "24 bits");
    let ns = (hpet1 - hpet0) * 10;
    let expected = ns * 3_579_545 / 1_000_000_000;
    let ticks = u64::from(pm1.wrapping_sub(pm0) & 0xff_ffff);
    assert!(expected > 100, "a stretch of {ns} ns");
    assert!(ticks.abs_diff(expected) <= 1, "{ticks} PM timer ticks in {ns} ns");
    wr(PM_TMR, 4, 0);
    assert!(rd(PM_TMR, 4) >= pm1);

    assert_eq!(rd(PM1_STS, 2), 1, "TMR_STS");
    wr(PM1_STS, 2, 1);
    assert_eq!(rd(PM1_STS, 2), 0);
    assert_eq!(rd(PM1_EN, 2), 0);
    wr(PM1_EN, 2, 1 << 8 | 1 << 10); // PWRBTN_EN, RTC_EN
    assert_eq!((rd(PM1_EN, 2), rd(PM1_STS, 2)), (1 << 8 | 1 << 10, 0));

    assert_eq!(rd(PM1_CNT, 2), 0);
    wr(SMI_CMD, 1, 2);
    assert_eq!((rd(PM1_CNT, 2), rd(SMI_CMD, 1)), (SCI_EN, 2));
    wr(SMI_CMD, 1, 3);
    assert_eq!((rd(PM1_CNT, 2), rd(SMI_CMD, 1)), (0, 3));
    wr(APM_STS, 1, 0x5a);
    assert_eq!(rd(APM_STS, 1), 0x5a);
    wr(SMI_CMD, 1, 2);
    wr(PM1_CNT, 2, SCI_EN | 5 << 10);
    assert_eq!(rd(PM1_CNT, 2), SCI_EN | 5 << 10);
    wr(PM1_CNT, 2, SCI_EN | 3 << 10 | SLP_EN);
    assert_eq!(rd(PM1_CNT, 2), SCI_EN | 3 << 10);

    assert_eq!((rd(GPE0_STS, 4), rd(GPE0_STS + 4, 4)), (0, 0));
    wr(GPE0_STS, 4, u32::MAX);
    assert_eq!(rd(GPE0_STS, 4), 0);
    wr(GPE0_EN, 2, 0x0201);
    wr(GPE0_EN + 4, 1, 0x80);
    assert_eq!((rd(GPE0_EN, 4), rd(GPE0_EN + 1, 1), rd(GPE0_EN + 4, 4)), (0x0201, 0x02, 0x80));

    assert_eq!(rd(RST_CNT, 1), 0);
    wr(RST_CNT, 1, 0xfb);
    assert_eq!(rd(RST_CNT, 1), 0x0a, "FULL_RST, SYS_RST");
    // The vendor and device ID of the host bridge (bus 0, slot 0), 8086:29c0.
    wr(PCI_CONFIG_ADDRESS, 4, 0x8000_0000);
    assert_eq!(rd(PCI_CONFIG_ADDRESS, 4), 0x8000_0000);
    assert_eq!(rd(PCI_CONFIG_DATA, 4), 0x29c0_8086);
    assert_eq!(rd(RST_CNT, 1), 0x0a);

    // S5 as a kernel writes it: the sleep type, then the sleep type with SLP_EN.
    let cnt = rd(PM1_CNT, 2) & !(SLP_TYP | SLP_EN);
    wr(PM1_CNT, 2, cnt);
    wr(PM1_CNT, 2, cnt | SLP_EN);
    unreachable!("the machine is off");
}
