//@compile-flags: -Zkmiri-toml=dev/test_utils/no-paging.toml

//! Without `cmdline` and `[initrd]` in the KMiri config (see
//! boot-cmdline-initrd), the boot loader passed neither: the address and the
//! length are 0.

#![no_main]

#[path = "../../../dev/test_utils/boot_info.rs"]
mod boot_info;

#[unsafe(no_mangle)]
fn miri_start(argc: isize, argv: *const *const u8) -> isize {
    let boot = boot_info::BootInfo::get(argc, argv);
    assert_eq!((boot.cmdline(), boot.cmdline_len), (None, 0));
    assert_eq!((boot.initrd, boot.initrd_len), (0, 0));
    0
}
