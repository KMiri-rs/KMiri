// The program has no `main` and no `miri_start` of its own: its entry point is
// the `miri_start` of a crate it links, as a linker takes a kernel's `_start`
// from the kernel library when it links a test binary.
#![no_main]

#[allow(unused_extern_crates)] // linked only for its entry point
extern crate kmiri_entry_dep;
