//@compile-flags: -Zkmiri-toml=dev/test_utils/ram-size-64m.toml

//! The machine's memory map, as firmware reports it to a kernel's boot code, has
//! the RAM size of the KMiri config (RAM starts at physical address 0).
//!
//! Expected: the configured 64 MiB, not the 128 MiB default.

#![no_main]

#[path = "../../../dev/test_utils/boot_info.rs"]
mod boot_info;

#[unsafe(no_mangle)]
fn miri_start(argc: isize, argv: *const *const u8) -> isize {
    // The entries are RAM that the kernel may use and RAM that firmware keeps.
    let memory = boot_info::BootInfo::get(argc, argv).memory();
    assert_eq!(memory.iter().map(|m| m.base + m.len).max(), Some(0x0400_0000));
    assert!(memory.iter().all(|m| m.kind == 1 || m.kind == 2));
    0
}
