//@compile-flags: -Zkmiri-toml=dev/test_utils/ram-size-64m.toml

//! The machine's memory map, as firmware reports it to a kernel's boot code, has
//! the RAM size of the KMiri config (RAM starts at physical address 0).
//!
//! Expected: the configured 64 MiB, not the 128 MiB default.

extern "Rust" {
    fn kern_miri_memory_map_entry(
        index: usize,
        base: *mut usize,
        len: *mut usize,
        kind: *mut u32,
    ) -> bool;
}

fn main() {
    // The entries are RAM that the kernel may use and RAM that firmware keeps.
    let entry = |index| {
        let (mut base, mut len, mut kind) = (0, 0, 0);
        unsafe { kern_miri_memory_map_entry(index, &mut base, &mut len, &mut kind) }
            .then_some((base, len))
    };
    let (mut ram_end, mut index) = (0, 0);
    while let Some((base, len)) = entry(index) {
        ram_end = ram_end.max(base + len);
        index += 1;
    }
    assert_eq!(ram_end, 0x0400_0000);
    // The end of the map, and past it.
    assert!(index > 0);
    for past in [index, index + 1, usize::MAX] {
        assert_eq!(entry(past), None);
    }
}
