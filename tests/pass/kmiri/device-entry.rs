//@compile-flags: -Zkmiri-toml=dev/test_utils/irq-lines.toml -Zmiri-permissive-provenance
//! A kernel finds the devices of the machine with `kern_miri_device_entry`:
//! virtio-mmio devices, by the address of their registers, whatever their
//! order in the config, and the empty slots with them.

use std::ptr::with_exposed_provenance;

unsafe extern "Rust" {
    fn kern_miri_device_entry(
        index: usize,
        base: *mut usize,
        len: *mut usize,
        line: *mut u32,
        flags: *mut u32,
    ) -> bool;
}

fn entry(index: usize) -> Option<(usize, usize, u32, u32)> {
    let (mut base, mut len, mut line, mut flags) = (1, 2, 3, 4);
    let exists =
        unsafe { kern_miri_device_entry(index, &mut base, &mut len, &mut line, &mut flags) };
    if !exists {
        assert_eq!((base, len, line, flags), (1, 2, 3, 4), "left as they were");
        return None;
    }
    Some((base, len, line, flags))
}

fn main() {
    let devices: Vec<_> = (0..).map_while(entry).collect();
    assert_eq!(
        devices,
        [(0x1000_1000, 0x200, 7, 0), (0x1000_2000, 0x200, 3, 0), (0x1000_3000, 0x200, 5, 0)]
    );
    assert_eq!(entry(usize::MAX), None);
    // The device ID register: two keyboards and an empty slot.
    let ids: Vec<u32> = devices
        .iter()
        .map(|device| unsafe { with_exposed_provenance::<u32>(device.0 + 8).read_volatile() })
        .collect();
    assert_eq!(ids, [18, 18, 0]);
}
