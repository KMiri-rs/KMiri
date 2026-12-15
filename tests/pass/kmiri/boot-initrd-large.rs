//@compile-flags: -Zkmiri-toml=dev/test_utils/boot-initrd-large.toml -Zmiri-permissive-provenance

//! An initial RAM disk larger than the firmware-reserved region of the default
//! memory map (128 KiB) still gets a place there, next to the ACPI tables and
//! the command line, as a boot loader places an initial RAM disk of any size
//! (see boot-cmdline-initrd): the default map reserves room for them.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

unsafe extern "Rust" {
    fn kern_miri_initrd(len: *mut usize) -> usize;
}

fn main() {
    unsafe { prepare_paging() };
    let mut len = 0;
    let initrd = unsafe { kern_miri_initrd(&mut len) };
    let file = include_bytes!("../../../dev/test_utils/initrd-160k.bin");
    assert_eq!(len, file.len());
    assert_eq!(unsafe { std::slice::from_raw_parts(at(LINEAR + initrd), len) }, file);
}
