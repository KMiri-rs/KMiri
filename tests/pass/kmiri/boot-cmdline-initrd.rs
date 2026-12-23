//@compile-flags: -Zkmiri-toml=dev/test_utils/boot-blobs.toml -Zmiri-permissive-provenance

//! What a boot loader hands to the kernel besides the memory map: the kernel
//! command line (`cmdline`, QEMU's `-append`) and an initial RAM disk
//! (`[initrd]`, QEMU's `-initrd`). The command line is part of the boot information,
//! which the kernel reads before and after it set up its mappings; a NUL byte ends it,
//! which its length does not count. The RAM disk lies in firmware-reserved memory, on
//! pages of its own, and the kernel reads it with plain loads through any mapping.

#![no_main]

#[path = "../../../dev/test_utils/boot_info.rs"]
mod boot_info;
#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

#[unsafe(no_mangle)]
fn miri_start(argc: isize, argv: *const *const u8) -> isize {
    let boot = boot_info::BootInfo::get(argc, argv);
    let expected = b"console=ttyS0 init=/bin/sh";
    assert_eq!(boot.cmdline().unwrap(), b"console=ttyS0 init=/bin/sh\0");
    unsafe { prepare_paging() };
    assert_eq!(boot.cmdline_len, expected.len());
    assert_eq!(boot.cmdline().unwrap(), b"console=ttyS0 init=/bin/sh\0");
    // It is all in the boot information.
    let end = boot.cmdline.addr() + boot.cmdline_len + 1;
    assert_eq!(end, std::ptr::from_ref(boot).addr() + boot.size);

    let file = include_bytes!("../../../dev/test_utils/kalloc-file.bin");
    assert_eq!(boot.initrd_len, file.len());
    assert_eq!(boot.initrd % 4096, 0);
    let initrd = unsafe { std::slice::from_raw_parts(at(LINEAR + boot.initrd), boot.initrd_len) };
    assert_eq!(initrd, file);
    0
}
