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

unsafe extern "Rust" {
    fn kern_miri_mmio_read(ptr: *const u8, size: usize) -> u64;
    fn kern_miri_mmio_write(ptr: *mut u8, size: usize, value: u64);
}

const SLEEP_CTL: usize = 0xfea0_0200;
const SLEEP_STS: usize = SLEEP_CTL + 1;
const RESET: usize = SLEEP_CTL + 2;
const SLP_TYP_S5: u64 = 5 << 2;
const SLP_EN: u64 = 1 << 5;

fn main() {
    unsafe {
        prepare_paging();
        for reg in [SLEEP_CTL, SLEEP_STS, RESET] {
            assert_eq!(kern_miri_mmio_read(at(LINEAR + reg), 1), 0);
        }
        // No `SLP_EN`, another sleep type, the status register, and a reset
        // register value that is not the reset value: nothing happens.
        kern_miri_mmio_write(at(LINEAR + SLEEP_CTL), 1, SLP_TYP_S5);
        kern_miri_mmio_write(at(LINEAR + SLEEP_CTL), 1, SLP_EN | 3 << 2);
        kern_miri_mmio_write(at(LINEAR + SLEEP_STS), 1, 0x80);
        kern_miri_mmio_write(at(LINEAR + RESET), 1, 0x41);
        assert_eq!(kern_miri_mmio_read(at(LINEAR + SLEEP_CTL), 1), 0);

        kern_miri_mmio_write(at(LINEAR + SLEEP_CTL), 1, SLP_EN | SLP_TYP_S5);
    }
    unreachable!("the machine is off");
}
