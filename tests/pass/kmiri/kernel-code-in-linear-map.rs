//@compile-flags: -Zkmiri-toml=dev/test_utils/linear-kernel.toml -Zmiri-permissive-provenance

//! With `kernel_code_in_linear_map`, the kernel image is linked into the
//! linear mapping of physical memory (at 0xffff_8000_0000_0000 plus its
//! physical address) rather than at 0xffff_ffff_8000_0000: the statics and
//! the boot stack have addresses there, so a kernel that computes a physical
//! address from one by subtracting the base of the linear mapping reaches the
//! same memory through its page table.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

static VALUE: u32 = 7;

fn in_linear_map(addr: usize) -> bool {
    (LINEAR..LINEAR + 0x800_0000).contains(&addr)
}

fn main() {
    let local = 3u32;
    let (value, local_addr) = ((&raw const VALUE).expose_provenance(), (&raw const local).addr());
    assert!(in_linear_map(value) && in_linear_map(local_addr));

    // Through the kernel's own mapping of physical memory: the 512 GiB at
    // `LINEAR` onto physical 0, as the boot page table has it.
    unsafe {
        kern_miri_alloc_pages(PT, 1);
        kern_miri_retype_pages(PT, 1, TypedKind::PageTable, 8);
        at(LINEAR + PT + ((LINEAR >> 39) & 511) * 8).cast::<usize>().write(0x81);
        kern_miri_set_root_page_table(PT);
    }
    let paddr = value - LINEAR;
    assert_eq!(unsafe { at(LINEAR + paddr).cast::<u32>().read() }, 7);
    assert_eq!(VALUE, 7);
}
