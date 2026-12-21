//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-net.toml -Zmiri-permissive-provenance

//! A volatile access to a device of a type that is not an integer and has at
//! most 8 bytes, as virtio-net's MAC address (`ReadOnly<[u8; 6]>` in
//! virtio-drivers): on x86-64 rustc moves it as an integer of its size and the
//! backend as accesses of 8, 4, 2 and 1 bytes, which the device gets
//! (`[u8; 6]`: 4 bytes, then 2). Here on the configuration space of the virtio
//! network device, the MAC address and then the status, which takes accesses
//! of 1, 2 and 4 bytes, and on its registers, which take 4.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

const DEVICE: usize = 0x1000_8000;
/// The device's configuration.
const CONFIG: usize = DEVICE + 0x100;

fn reg<T>(addr: usize) -> *mut T {
    at(LINEAR + addr).cast()
}

#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(C)]
struct Halves {
    low: u16,
    high: u16,
}

fn main() {
    unsafe {
        prepare_paging();
        // 6 bytes: 4, then 2.
        assert_eq!(reg::<[u8; 6]>(CONFIG).read_volatile(), [0x52, 0x54, 0x00, 0x12, 0x34, 0x56]);
        // 3 bytes: 2, then 1; 5: 4, then 1; 7: 4, 2, then 1. The status
        // follows the address: the link is up.
        assert_eq!(reg::<[u8; 3]>(CONFIG).read_volatile(), [0x52, 0x54, 0x00]);
        assert_eq!(reg::<[u8; 5]>(CONFIG).read_volatile(), [0x52, 0x54, 0x00, 0x12, 0x34]);
        assert_eq!(reg::<[u8; 7]>(CONFIG).read_volatile(), [0x52, 0x54, 0x00, 0x12, 0x34, 0x56, 1]);
        // A struct of 4 bytes: one access.
        assert_eq!(reg::<Halves>(CONFIG + 4).read_volatile(), Halves { low: 0x5634, high: 1 });

        // A store of `[u8; 4]` selects the second word of the device features.
        reg::<[u8; 4]>(DEVICE + 0x014).write_volatile([1, 0, 0, 0]);
        assert_eq!(reg::<u32>(DEVICE + 0x010).read_volatile() & 1, 1, "VIRTIO_F_VERSION_1");
    }
}
