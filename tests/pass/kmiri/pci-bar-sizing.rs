//@compile-flags: -Zkmiri-toml=dev/test_utils/pci.toml -Zmiri-permissive-provenance

//! The base address registers of a PCI function behave as the PCI
//! specification and QEMU's `pci_update_mappings` have them:
//!
//! - The machine assigns the BARs before the kernel starts, each aligned to
//!   its size, in the order of the slots: from `mem64_base` (0xfe000000) for
//!   64-bit prefetchable BARs (BAR 4 of the entropy device at 0xfe000000,
//!   that of the block device at 0xfe004000) and from `mem32_base`
//!   (0xfebd0000) for 32-bit ones (the 4 KiB BAR 1 of the MSI-X table of the
//!   entropy device at 0xfebd0000, of the block device at 0xfebd1000).
//! - Writing all ones and reading back gives the size: BAR 4 is 16 KiB, so
//!   the low register reads 0xffffc00c (the address bits above 14, and the
//!   64-bit prefetchable flags) and the high one 0xffffffff.
//! - The BAR is in the address space while the memory space bit of the command
//!   register is set and its address is not 0. Otherwise nothing is at its
//!   address, where a load reads 0.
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
        assert_eq!(ecam_read(1, 0x14, 4), 0xfebd_0000);
        assert_eq!(ecam_read(2, 0x14, 4), 0xfebd_1000);
        for unused in [0x10, 0x18, 0x1c] {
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
        // A 32-bit BAR has no flags; its 4 KiB size shows in the low 12 bits.
        ecam_write(1, 0x14, 4, 0xffff_ffff);
        assert_eq!(ecam_read(1, 0x14, 4), 0xffff_f000);
        ecam_write(1, 0x14, 4, 0xfebd_0000);

        // In the address space: the common configuration of the entropy device
        // reads `num_queues` = 1 at 0x12.
        let common = |bar: usize| at(LINEAR + bar + 0x12).cast::<u16>().read_volatile();
        assert_eq!(common(0xfe00_0000), 1);
        assert_eq!(common(0xfe00_4000), 1);
        // Memory space off: nothing is there.
        ecam_write(1, 4, 2, 0);
        assert_eq!(common(0xfe00_0000), 0);
        assert_eq!(common(0xfe00_4000), 1);
        ecam_write(1, 4, 2, 2);
        assert_eq!(common(0xfe00_0000), 1);
        // Moved.
        ecam_write(1, BAR4, 4, 0xfe10_0000);
        assert_eq!(ecam_read(1, BAR4, 4), 0xfe10_000c);
        assert_eq!(common(0xfe00_0000), 0);
        assert_eq!(common(0xfe10_0000), 1);
        // Moved above 4 GiB.
        ecam_write(1, BAR5, 4, 1);
        assert_eq!(common(0xfe10_0000), 0);
        assert_eq!(bar_read(0x1_fe10_0000, 0x12, 2), 1);
    }
}
