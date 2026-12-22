//@compile-flags: -Zkmiri-toml=dev/test_utils/smp2-paging.toml -Zmiri-permissive-provenance
//! In the copy of the CPU-local section for another CPU, each variable is an object of its
//! own, as in the section itself: a write that starts at one and runs into the next one is
//! reported. A copy of the section as one block of bytes could not tell where a variable
//! ends, and the kernel cannot either. This is what `kern_miri_link_section_copy` is for.

#[path = "../../../dev/test_utils/smp.rs"]
mod smp;
#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use std::sync::atomic::AtomicU64;

#[unsafe(link_section = ".cpu_local")]
static A: AtomicU64 = AtomicU64::new(1);
#[unsafe(link_section = ".cpu_local")]
static B: AtomicU64 = AtomicU64::new(2);
/// Physical address of the copy, and its virtual address.
const COPY_PADDR: usize = 0x0200_0000;
const COPY: usize = utils::LINEAR + COPY_PADDR;

fn main() {
    let (a, b) = (smp::local(COPY, &A) as usize, smp::local(COPY, &B) as usize);
    let (first, last) = (a.min(b), a.max(b));
    unsafe {
        utils::prepare_paging();
        smp::copy_section(COPY_PADDR, COPY);
        // From the start of one variable to the end of the other one.
        utils::at(first).write_bytes(0, last + 8 - first); //~ ERROR: only 8 bytes from the end of the allocation
    }
}
