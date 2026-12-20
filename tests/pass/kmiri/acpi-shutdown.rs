//@compile-flags: -Zkmiri-toml=dev/test_utils/acpi.toml -Zmiri-permissive-provenance

//! With `[acpi]` the machine has the registers of QEMU microvm's generic
//! event device at 0xfea0_0200, which the FADT names as its sleep control and
//! status registers (see acpi-tables). They are byte registers that read 0.
//! Writing the sleep type of S5 (5, the DSDT's `\_S5`) together with `SLP_EN`
//! to the sleep control register turns the machine off: the run ends there
//! with exit code 0, as QEMU exits when its guest shuts down. Other writes do
//! nothing.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

const SLEEP_CTL: usize = 0xfea0_0200;
const SLEEP_STS: usize = SLEEP_CTL + 1;
const RESET: usize = SLEEP_CTL + 2;
const SLP_TYP_S5: u64 = 5 << 2;
const SLP_EN: u64 = 1 << 5;

fn main() {
    unsafe {
        prepare_paging();
        for reg in [SLEEP_CTL, SLEEP_STS, RESET] {
            assert_eq!(at(LINEAR + reg).read_volatile(), 0);
        }
        // No `SLP_EN`, another sleep type, the status register, and a reset
        // register value that is not the reset value: nothing happens.
        at(LINEAR + SLEEP_CTL).write_volatile(SLP_TYP_S5 as u8);
        at(LINEAR + SLEEP_CTL).write_volatile((SLP_EN | 3 << 2) as u8);
        at(LINEAR + SLEEP_STS).write_volatile(0x80);
        at(LINEAR + RESET).write_volatile(0x41);
        assert_eq!(at(LINEAR + SLEEP_CTL).read_volatile(), 0);

        at(LINEAR + SLEEP_CTL).write_volatile((SLP_EN | SLP_TYP_S5) as u8);
    }
    unreachable!("the machine is off");
}
