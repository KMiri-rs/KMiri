//@compile-flags: -Zkmiri-toml=dev/test_utils/pci.toml -Zmiri-permissive-provenance

//! The registers behind a BAR of a PCI function are a device's register
//! window like any other (see device-window-reference): a driver may point at
//! a register structure there, as virtio drivers do with the common
//! configuration (`&raw const (*common_cfg).num_queues`), and reach each
//! register with a volatile access.

#[path = "../../../dev/test_utils/pci_util.rs"]
mod utils;

use std::ptr::{read_volatile, write_volatile};

use utils::*;

/// The start of `struct virtio_pci_common_cfg` (VIRTIO 1.3, 4.1.4.3).
#[repr(C)]
struct CommonCfg {
    device_feature_select: u32,
    device_feature: u32,
    driver_feature_select: u32,
    driver_feature: u32,
    config_msix_vector: u16,
    num_queues: u16,
    device_status: u8,
    config_generation: u8,
    queue_select: u16,
    queue_size: u16,
}

fn main() {
    unsafe {
        let bar = init_device(SLOT_BLK as usize);
        let common = at(LINEAR + bar + COMMON).cast::<CommonCfg>();
        assert_eq!(read_volatile(&raw const (*common).num_queues), 1);
        write_volatile(&raw mut (*common).queue_select, 0);
        assert_eq!(read_volatile(&raw const (*common).queue_size), QUEUE_SIZE as u16);
        // A reference to the whole structure is valid as well.
        let common: &CommonCfg = &*common;
        assert_eq!(read_volatile(&raw const common.num_queues), 1);
    }
}
