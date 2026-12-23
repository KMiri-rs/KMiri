//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! A volatile access at an address that maps outside RAM (which is 128 MiB
//! here) where no device is. What a machine does then depends on the machine;
//! KMiri reports it, on every target.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        prepare_paging();
        // RAM is ordinary memory.
        let mut ram: u32 = 0;
        let ram = &raw mut ram;
        ram.write_volatile(0x1234_5678);
        assert_eq!(ram.cast::<u8>().read_volatile(), 0x78);

        at(LINEAR + 0xfeb0_0000).cast::<u32>().read_volatile(); //~ ERROR: neither memory that the kernel has nor a device
    }
}
