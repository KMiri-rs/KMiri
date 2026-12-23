//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-rng-translated.toml -Zmiri-permissive-provenance

//! A machine that translates the addresses the devices use (`dma_translation`):
//! the kernel chooses the device address of the memory it hands over, which
//! has nothing to do with the physical one.
//!
//! - The boot information tells the kernel so.
//! - Pages that are contiguous for the kernel are contiguous for the device,
//!   wherever they are in physical memory.
//! - An access of the device may go over ranges handed over one by one.
//! - Memory handed over twice at one device address may be accessed in both
//!   directions.

#![no_main]

#[path = "../../../dev/test_utils/boot_info.rs"]
mod boot_info;
#[path = "../../../dev/test_utils/scattered_pages.rs"]
mod scattered_pages;
#[path = "../../../dev/test_utils/virtio_rng.rs"]
mod utils;

use scattered_pages::*;
use utils::*;

/// Device addresses, above 4 GiB.
const RINGS_FOR_DEVICE: usize = 0x10_0000_0000;
const DATA_FOR_DEVICE: usize = 0x20_0000_0000;

static mut FIRST: [u8; 16] = [0; 16];
static mut SECOND: [u8; 16] = [0; 16];

#[unsafe(no_mangle)]
fn miri_start(argc: isize, argv: *const *const u8) -> isize {
    let boot = boot_info::BootInfo::get(argc, argv);
    unsafe {
        let device = boot.devices()[0];
        assert_eq!((device.base, device.line, boot.flags), (DEVICE, LINE as usize, 1));

        // VIRTIO_F_VERSION_1 and VIRTIO_F_ACCESS_PLATFORM.
        init_device_with(1 << 32 | 1 << 33, RINGS_FOR_DEVICE);

        map_scattered_pages();
        kern_miri_dma_map(DATA_FOR_DEVICE, at(PAGES), 0x2000, 1);
        request(0, DATA_FOR_DEVICE + 0x1000 - 8, 16);
        assert_eq!(used(0), (0, 16));
        kern_miri_dma_unmap(DATA_FOR_DEVICE, 0x2000);
        let filled = |paddr| phys::<[u8; 8]>(paddr).read_volatile() != [0; 8];
        assert!(filled(A + 0x1000 - 8), "the end of the first page");
        assert!(filled(B), "the start of the second page");
        assert!(!filled(A + 0x1000), "the memory after the first page");

        let first = (&raw mut FIRST).cast::<u8>();
        let second = (&raw mut SECOND).cast::<u8>();
        kern_miri_dma_map(DATA_FOR_DEVICE, first, 16, 1);
        kern_miri_dma_map(DATA_FOR_DEVICE + 16, second, 16, 1);
        request(1, DATA_FOR_DEVICE, 32);
        assert_eq!(used(1), (1, 32));
        kern_miri_dma_unmap(DATA_FOR_DEVICE, 16);
        kern_miri_dma_unmap(DATA_FOR_DEVICE + 16, 16);
        assert_ne!(first.cast::<[u8; 16]>().read(), [0; 16]);
        assert_ne!(second.cast::<[u8; 16]>().read(), [0; 16]);

        first.write_bytes(0, 16);
        kern_miri_dma_map(DATA_FOR_DEVICE, first, 16, 1);
        kern_miri_dma_map(DATA_FOR_DEVICE, first, 16, 0);
        request(2, DATA_FOR_DEVICE, 16);
        kern_miri_dma_unmap(DATA_FOR_DEVICE, 16);
        kern_miri_dma_unmap(DATA_FOR_DEVICE, 16);
        assert_ne!(first.cast::<[u8; 16]>().read(), [0; 16]);
    }
    0
}
