//@compile-flags: -Zkmiri-toml=dev/test_utils/ram-size-64m.toml

//! The machine's memory map, as firmware reports it to a kernel's boot code, has
//! the RAM size of the KMiri config (RAM starts at physical address 0).
//!
//! Expected: the configured 64 MiB, not the 128 MiB default.

extern "Rust" {
    fn kern_miri_memory_map_len() -> usize;
    fn kern_miri_memory_map_entry(
        index: usize,
        base: *mut usize,
        len: *mut usize,
        kind: *mut u32,
    ) -> bool;
}

fn main() {
    // The entries are RAM that the kernel may use and RAM that firmware keeps.
    let mut ram_end = 0;
    for index in 0..unsafe { kern_miri_memory_map_len() } {
        let (mut base, mut len, mut kind) = (0, 0, 0);
        assert!(unsafe { kern_miri_memory_map_entry(index, &mut base, &mut len, &mut kind) });
        ram_end = ram_end.max(base + len);
    }
    assert_eq!(ram_end, 0x0400_0000);
}
