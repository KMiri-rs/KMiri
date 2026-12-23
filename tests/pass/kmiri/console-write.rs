//@compile-flags: -Zkmiri-toml=dev/test_utils/no-paging.toml
//! What a kernel stores byte by byte in the transmit register of the console goes to standard
//! output as it is.

#![no_main]

#[path = "../../../dev/test_utils/boot_info.rs"]
mod boot_info;

#[unsafe(no_mangle)]
fn miri_start(argc: isize, argv: *const *const u8) -> isize {
    let boot = boot_info::BootInfo::get(argc, argv);
    boot.print(b"hello ");
    boot.print("from the kernel: \u{4f60}\u{597d}\n".as_bytes());
    0
}
