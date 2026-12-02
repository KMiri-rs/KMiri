//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-mmio-empty.toml -Zmiri-permissive-provenance
//! An access that is not one whole 4-byte register of an empty VirtIO MMIO
//! transport is reported.

fn main() {
    unsafe { std::ptr::read_volatile(0x1001001 as *const u8) }; //~ ERROR: only aligned 4-byte integer accesses to its registers are modelled
}
