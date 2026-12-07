//@compile-flags: -Zkmiri-toml=dev/test_utils/pci.toml -Zmiri-permissive-provenance

//! The base address registers of a PCI function behave as the PCI
//! specification and QEMU's `pci_update_mappings` have them:
//!
//! - The machine assigns the BARs before the kernel starts, from `mem64_base`
//!   (0xfe000000) for 64-bit prefetchable BARs, each aligned to its size, in
//!   the order of the slots: BAR 4 of the entropy device at 0xfe000000, that
//!   of the block device at 0xfe004000.
//! - Writing all ones and reading back gives the size: BAR 4 is 16 KiB, so
//!   the low register reads 0xffffc00c (the address bits above 14, and the
//!   64-bit prefetchable flags) and the high one 0xffffffff.
//! - The BAR is in the address space while the memory space bit of the command
//!   register is set and its address is not 0. Elsewhere the bus floats.
//! - Moving the BAR moves the registers with it.

#[path = "../../../dev/test_utils/pci_util.rs"]
mod utils;

use utils::*;

const BAR4: usize = 0x20;
const BAR5: usize = 0x24;

fn main() {
    unsafe {
        paging();
        assert_eq!(ecam_read(1, BAR4, 4), 0xfe00_000c);
        assert_eq!(ecam_read(1, BAR5, 4), 0);
        assert_eq!(ecam_read(2, BAR4, 4), 0xfe00_400c);
        for unused in [0x10, 0x14, 0x18, 0x1c] {
            assert_eq!(ecam_read(1, unused, 4), 0, "no BAR {}", (unused - 0x10) / 4);
        }

        // Sizing, then restoring.
        ecam_write(1, BAR4, 4, 0xffff_ffff);
        ecam_write(1, BAR5, 4, 0xffff_ffff);
        assert_eq!(ecam_read(1, BAR4, 4), 0xffff_c00c);
        assert_eq!(ecam_read(1, BAR5, 4), 0xffff_ffff);
        assert_eq!(ecam_read(2, BAR4, 4), 0xfe00_400c, "the other function");
        ecam_write(1, BAR4, 4, 0xfe00_0000);
        ecam_write(1, BAR5, 4, 0);
        assert_eq!(ecam_read(1, BAR4, 4), 0xfe00_000c);

        // In the address space: the common configuration of the entropy device
        // reads `num_queues` = 1 at 0x12.
        let common = |bar: usize| kern_miri_mmio_read(at(LINEAR + bar + 0x12), 2);
        assert_eq!(common(0xfe00_0000), 1);
        assert_eq!(common(0xfe00_4000), 1);
        // Memory space off: the bus floats.
        ecam_write(1, 4, 2, 0);
        assert_eq!(common(0xfe00_0000), 0xffff);
        assert_eq!(common(0xfe00_4000), 1);
        ecam_write(1, 4, 2, 2);
        assert_eq!(common(0xfe00_0000), 1);
        // Moved.
        ecam_write(1, BAR4, 4, 0xfe10_0000);
        assert_eq!(ecam_read(1, BAR4, 4), 0xfe10_000c);
        assert_eq!(common(0xfe00_0000), 0xffff);
        assert_eq!(common(0xfe10_0000), 1);
        // Moved above 4 GiB.
        ecam_write(1, BAR5, 4, 1);
        assert_eq!(common(0xfe10_0000), 0xffff);
        assert_eq!(bar_read(0x1_fe10_0000, 0x12, 2), 1);
    }
}
