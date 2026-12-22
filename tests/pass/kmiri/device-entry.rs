//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-lines.toml -Zmiri-permissive-provenance
//! A kernel finds the devices of the machine in the boot information:
//! virtio-mmio devices, by the address of their registers, whatever their
//! order in the config, and the empty slots with them.

#![no_main]

#[path = "../../../dev/test_utils/boot_info.rs"]
mod boot_info;

use std::ptr::with_exposed_provenance;

#[unsafe(no_mangle)]
fn miri_start(argc: isize, argv: *const *const u8) -> isize {
    let boot = boot_info::BootInfo::get(argc, argv);
    let devices: Vec<_> = boot.devices().iter().map(|d| (d.base, d.len, d.line)).collect();
    assert_eq!(
        devices,
        [(0x1000_1000, 0x200, 7), (0x1000_2000, 0x200, 3), (0x1000_3000, 0x200, 5)]
    );
    assert_eq!(boot.flags, 0);
    // The device ID register: two keyboards and an empty slot.
    let ids: Vec<u32> = devices
        .iter()
        .map(|device| unsafe { with_exposed_provenance::<u32>(device.0 + 8).read_volatile() })
        .collect();
    assert_eq!(ids, [18, 18, 0]);
    0
}
