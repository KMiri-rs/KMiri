//@compile-flags: -Zkmiri-toml=dev/test_utils/pci.toml -Zmiri-permissive-provenance

//! The configuration space of `[pci]` through the I/O ports 0xcf8 (address)
//! and 0xcfc (data), as on QEMU's `q35`:
//!
//! - Slot 0 is the host bridge (8086:29c0); the devices are in the slots the
//!   config gives, with the IDs, class, subsystem and interrupt pin of QEMU's
//!   modern virtio devices.
//! - With the enable bit of the address clear, the data port reads as all ones.
//!   So do a slot with no device, function 1 and bus 1.
//! - The data port takes 1-, 2- and 4-byte accesses at its own offset; the
//!   address register is read and written whole or in parts. Port 0xcf9, which
//!   is q35's reset control register and not part of the address register,
//!   floats.
//! - Only the registers QEMU makes writable change: the command register (its
//!   bits 0x074f), the cache line size and the interrupt line.
//! - The capabilities form QEMU's list, in reverse order of addition, at the
//!   offsets QEMU's layout gives them.

#[path = "../../../dev/test_utils/pci_util.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        assert_eq!(port_read(SLOT_HOST, 0, 4), 0x29c0_8086);
        assert_eq!(port_read(SLOT_HOST, 8, 4), 0x0600_0000);
        assert_eq!(port_read(SLOT_RNG, 0, 4), 0x1044_1af4);
        assert_eq!(port_read(SLOT_BLK, 0, 4), 0x1042_1af4);
        assert_eq!(port_read(SLOT_RNG, 8, 4), 0x00ff_0001, "other, revision 1");
        assert_eq!(port_read(SLOT_BLK, 8, 4), 0x0100_0001, "SCSI storage, revision 1");
        assert_eq!(port_read(SLOT_RNG, 0x2c, 4), 0x1100_1af4);
        assert_eq!(port_read(SLOT_RNG, 0x3c, 4), 0x0000_0100, "INTA");
        assert_eq!(port_read(SLOT_RNG, 4, 4), 0x0010_0002, "memory space on, capability list");
        assert_eq!(port_read(SLOT_HOST, 4, 4), 0);

        // Parts of a register.
        assert_eq!(port_read(SLOT_BLK, 0, 2), 0x1af4);
        assert_eq!(port_read(SLOT_BLK, 2, 2), 0x1042);
        assert_eq!(port_read(SLOT_BLK, 3, 1), 0x10);

        // The address register in parts.
        kern_miri_port_write(0xcf8, 4, config_address(SLOT_BLK, 0x34));
        assert_eq!(kern_miri_port_read(0xcfb, 1), 0x80, "the enable bit is in the top byte");
        assert_eq!(kern_miri_port_read(0xcfa, 2), 0x8000);
        kern_miri_port_write(0xcf8, 1, 0x40);
        assert_eq!(kern_miri_port_read(0xcf8, 4), config_address(SLOT_BLK, 0x40));
        kern_miri_port_write(0xcf8, 2, SLOT_RNG << 11);
        assert_eq!(kern_miri_port_read(0xcfc, 4), 0x1044_1af4, "the low half of the address was replaced");
        assert_eq!(kern_miri_port_read(0xcf9, 1), 0xff, "no device decodes 0xcf9");
        kern_miri_port_write(0xcf9, 1, 0x0e);
        assert_eq!(kern_miri_port_read(0xcf8, 2), SLOT_RNG << 11, "a write to 0xcf9 is not a write to the address register");

        // Nothing there.
        assert_eq!(port_read(SLOT_BLK + 1, 0, 4), 0xffff_ffff);
        kern_miri_port_write(0xcf8, 4, config_address(SLOT_BLK, 0) | 1 << 8);
        assert_eq!(kern_miri_port_read(0xcfc, 4), 0xffff_ffff, "function 1");
        kern_miri_port_write(0xcf8, 4, config_address(SLOT_BLK, 0) | 1 << 16);
        assert_eq!(kern_miri_port_read(0xcfc, 4), 0xffff_ffff, "bus 1");
        kern_miri_port_write(0xcf8, 4, config_address(SLOT_BLK, 0) & !(1 << 31));
        assert_eq!(kern_miri_port_read(0xcfc, 4), 0xffff_ffff, "not enabled");
        assert_eq!(kern_miri_port_read(0xcfc, 2), 0xffff);
        assert_eq!(kern_miri_port_read(0xcf8, 4), config_address(SLOT_BLK, 0) & !(1 << 31));

        // Writes.
        port_write(SLOT_RNG, 0, 4, 0);
        assert_eq!(port_read(SLOT_RNG, 0, 4), 0x1044_1af4, "vendor and device are read-only");
        port_write(SLOT_RNG, 4, 2, 0xffff);
        assert_eq!(port_read(SLOT_RNG, 4, 2), 0x074f);
        port_write(SLOT_RNG, 0x3c, 1, 0x5a);
        assert_eq!(port_read(SLOT_RNG, 0x3c, 4), 0x0000_015a, "interrupt line, not the pin");
        port_write(SLOT_RNG, 0xc, 1, 0x10);
        assert_eq!(port_read(SLOT_RNG, 0xc, 1), 0x10, "cache line size");
        assert_eq!(port_read(SLOT_BLK, 4, 2), 2, "the other function is untouched");

        // The capability list: MSI-X (ID 0x11), then the virtio ones (ID 9, with
        // the type: pci_cfg, notify, device, isr, common).
        let mut at = port_read(SLOT_BLK, 0x34, 1);
        let mut list = Vec::new();
        while at != 0 {
            let id = port_read(SLOT_BLK, at, 1);
            let cfg_type = if id == 9 { port_read(SLOT_BLK, at + 3, 1) } else { 0 };
            list.push((at, id, cfg_type));
            at = port_read(SLOT_BLK, at + 1, 1);
        }
        assert_eq!(
            list,
            [(0x98, 0x11, 0), (0x84, 9, 5), (0x70, 9, 2), (0x60, 9, 4), (0x50, 9, 3), (0x40, 9, 1)]
        );
    }
}
