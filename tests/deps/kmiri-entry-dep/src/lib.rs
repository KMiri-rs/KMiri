//! Defines the entry point, `miri_start`, in a library crate, the way a kernel
//! library does for the test binaries that link it (BlueOS's
//! `kernel_integration_test`, whose `_start` is in the kernel crate). Used by
//! `tests/pass-dep/kmiri/miri-start-in-dep.rs`.

#[no_mangle]
fn miri_start(_argc: isize, _argv: *const *const u8) -> isize {
    println!("entered at miri_start of kmiri-entry-dep");
    0
}
