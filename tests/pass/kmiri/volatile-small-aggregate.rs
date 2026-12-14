//@compile-flags: -Zkmiri-toml=dev/test_utils/qemu-ref-pci-net.toml -Zmiri-permissive-provenance

//! A volatile access to a device of a type that is not an integer and has at
//! most 8 bytes, as virtio-net's MAC address (`ReadOnly<[u8; 6]>` in
//! virtio-drivers): on x86-64 rustc moves it as an integer of its size and the
//! backend as accesses of 8, 4, 2 and 1 bytes, which the device gets
//! (`[u8; 6]`: 4 bytes, then 2). Here on the virtio network device of
//! `qemu-ref-pci-net.toml`, whose region takes aligned accesses only; the MAC
//! address, the status and the features are what `qemu-ref-pci-virtio-net`
//! shows on QEMU.

#[path = "../../../dev/test_utils/qemu_ref.rs"]
mod qemu_ref;

use qemu_ref::*;

/// The kernel's linear mapping, which `map_devices` sets up.
const LINEAR: usize = 0xffff_8000_0000_0000;
/// BAR 4, with the common configuration at its start.
const BAR: usize = 0xfe00_0000;
/// The device's configuration: the MAC address, then the status.
const CONFIG: usize = BAR + 0x2000;

fn reg<T>(addr: usize) -> *mut T {
    std::ptr::with_exposed_provenance_mut(LINEAR + addr)
}

#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(C)]
struct Halves {
    low: u16,
    high: u16,
}

fn main() {
    map_devices();
    // BAR 4 at `BAR`, with memory decoding and bus mastering on.
    wr16(0xb0048004, 0x0);
    wr32(0xb0048020, BAR as u32);
    wr32(0xb0048024, 0x0);
    wr16(0xb0048004, 0x6);
    unsafe {
        // 6 bytes: 4, then 2.
        assert_eq!(reg::<[u8; 6]>(CONFIG).read_volatile(), [0x52, 0x54, 0x00, 0x12, 0x34, 0x56]);
        // 8 bytes: one access (which virtio-pci takes as two of 4, as QEMU's
        // memory API does). The status follows the address: the link is up.
        assert_eq!(
            reg::<[u8; 8]>(CONFIG).read_volatile(),
            [0x52, 0x54, 0x00, 0x12, 0x34, 0x56, 1, 0]
        );
        // 3 bytes: 2, then 1; 5: 4, then 1; 7: 4, 2, then 1.
        assert_eq!(reg::<[u8; 3]>(CONFIG).read_volatile(), [0x52, 0x54, 0x00]);
        assert_eq!(reg::<[u8; 5]>(CONFIG).read_volatile(), [0x52, 0x54, 0x00, 0x12, 0x34]);
        assert_eq!(reg::<[u8; 7]>(CONFIG).read_volatile(), [0x52, 0x54, 0x00, 0x12, 0x34, 0x56, 1]);
        // A struct of 4 bytes: one access.
        assert_eq!(reg::<Halves>(CONFIG + 4).read_volatile(), Halves { low: 0x5634, high: 1 });

        // A store of `[u8; 4]` selects the second word of the device features.
        reg::<[u8; 4]>(BAR).write_volatile([1, 0, 0, 0]);
        assert_eq!(rd32(BAR), 1);
        assert_eq!(rd32(BAR + 4), 0x101);
    }
}
