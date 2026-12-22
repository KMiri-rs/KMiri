//@compile-flags: -Zkmiri-toml=dev/test_utils/no-paging.toml

//! The boot information does not change: a kernel that writes to it is reported.

#![no_main]

#[path = "../../../dev/test_utils/boot_info.rs"]
mod boot_info;

#[unsafe(no_mangle)]
fn miri_start(argc: isize, argv: *const *const u8) -> isize {
    let info = unsafe { *argv.offset(argc + 1) }.cast::<usize>().cast_mut();
    unsafe { info.add(2).write(8) }; //~ ERROR: read-only
    0
}
