//@compile-flags: -Zkmiri-toml=dev/test_utils/boot-initrd-large.toml -Zmiri-permissive-provenance

//! An initial RAM disk larger than the firmware-reserved region of the default
//! memory map (128 KiB) still gets a place there, as a boot loader places an initial RAM disk of any size
//! (see boot-cmdline-initrd): the default map reserves room for them.

#![no_main]

#[path = "../../../dev/test_utils/boot_info.rs"]
mod boot_info;
#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

#[unsafe(no_mangle)]
fn miri_start(argc: isize, argv: *const *const u8) -> isize {
    let boot = boot_info::BootInfo::get(argc, argv);
    unsafe { prepare_paging() };
    let (initrd, len) = (boot.initrd, boot.initrd_len);
    let file = include_bytes!("../../../dev/test_utils/initrd-160k.bin");
    assert_eq!(len, file.len());
    assert_eq!(unsafe { std::slice::from_raw_parts(at(LINEAR + initrd), len) }, file);
    0
}
