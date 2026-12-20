//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! KMiri models the `.cpu_local` section the way the linker does, so that a
//! kernel's own boot code sets its CPU-local base register to it:
//! `__cpu_local_start` / `__cpu_local_end` bound the section that holds the
//! `.cpu_local` statics, as the linker script provides them on hardware.

use std::sync::atomic::{AtomicU32, Ordering};

#[unsafe(link_section = ".cpu_local")]
static FIRST: AtomicU32 = AtomicU32::new(1);
#[unsafe(link_section = ".cpu_local")]
static SECOND: AtomicU32 = AtomicU32::new(2);

unsafe extern "C" {
    fn __cpu_local_start();
    fn __cpu_local_end();
}

fn main() {
    let start = __cpu_local_start as *const () as usize;
    let end = __cpu_local_end as *const () as usize;
    assert!(start < end);

    for var in [&FIRST, &SECOND] {
        let addr = var as *const AtomicU32 as usize;
        assert!(start <= addr && addr + size_of::<AtomicU32>() <= end);
    }

    // Base + offset reaches the variable.
    let offset = &SECOND as *const AtomicU32 as usize - start;
    let local = unsafe { &*((start + offset) as *const AtomicU32) };
    assert_eq!(local.load(Ordering::Relaxed), 2);
}
