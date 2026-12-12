//@compile-flags: -Zkmiri-toml=dev/test_utils/boot-blobs.toml -Zmiri-permissive-provenance

//! What a boot loader hands to the kernel besides the memory map: the kernel
//! command line (`cmdline`, QEMU's `-append`) and an initial RAM disk
//! (`[initrd]`, QEMU's `-initrd`). `kern_miri_cmdline` and `kern_miri_initrd`
//! return the physical address of each and store its length. Both lie in
//! firmware-reserved memory, on pages of their own that are clear of each
//! other and of the ACPI tables, and the kernel reads them with plain loads
//! through any mapping. The command line ends with a NUL byte, which its
//! length does not count.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

unsafe extern "Rust" {
    fn kern_miri_cmdline(len: *mut usize) -> usize;
    fn kern_miri_initrd(len: *mut usize) -> usize;
    fn kern_miri_acpi_rsdp() -> usize;
}

const PAGE: usize = 4096;

fn bytes(paddr: usize, len: usize) -> &'static [u8] {
    unsafe { std::slice::from_raw_parts(at(LINEAR + paddr), len) }
}

fn main() {
    unsafe { prepare_paging() };
    let (mut cmdline_len, mut initrd_len) = (0, 0);
    let cmdline = unsafe { kern_miri_cmdline(&mut cmdline_len) };
    let initrd = unsafe { kern_miri_initrd(&mut initrd_len) };
    let rsdp = unsafe { kern_miri_acpi_rsdp() };

    let expected = b"console=ttyS0 init=/bin/sh";
    assert_eq!(cmdline_len, expected.len());
    assert_eq!(bytes(cmdline, cmdline_len), expected);
    assert_eq!(bytes(cmdline, cmdline_len + 1)[cmdline_len], 0, "NUL-terminated");

    let file = include_bytes!("../../../dev/test_utils/kalloc-file.bin");
    assert_eq!(initrd_len, file.len());
    assert_eq!(bytes(initrd, initrd_len), file);

    // Page-aligned, and on different pages than each other and the ACPI tables.
    assert_eq!((cmdline % PAGE, initrd % PAGE), (0, 0));
    let pages = [cmdline / PAGE, initrd / PAGE, rsdp / PAGE];
    assert!(pages[0] != pages[1] && pages[0] != pages[2] && pages[1] != pages[2]);

    // The same data on every call.
    let mut len = 0;
    assert_eq!(unsafe { kern_miri_cmdline(&mut len) }, cmdline);
    assert_eq!(len, cmdline_len);
    assert_eq!(unsafe { kern_miri_initrd(&mut len) }, initrd);
    assert_eq!(len, initrd_len);
}
