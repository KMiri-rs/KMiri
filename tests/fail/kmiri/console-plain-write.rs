//@compile-flags: -Zkmiri-toml=dev/test_utils/no-paging.toml
//! The transmit register of the console is a device register: a store that is not volatile
//! is not modelled.

#![no_main]

#[path = "../../../dev/test_utils/boot_info.rs"]
mod boot_info;

#[unsafe(no_mangle)]
fn miri_start(argc: isize, argv: *const *const u8) -> isize {
    let boot = boot_info::BootInfo::get(argc, argv);
    unsafe { boot.console.write(b'a') }; //~ ERROR: in the register window of a device
    0
}
