//@compile-flags: -Zkmiri-toml=dev/test_utils/smp2-paging.toml -Zmiri-permissive-provenance
//! The boot information names the root of the page table that the first CPU starts with, so
//! that a kernel can keep for each CPU which root it uses, and go back to this one.

#![no_main]

#[path = "../../../dev/test_utils/boot_info.rs"]
mod boot_info;
#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

const WINDOW: usize = 1 << 39;

#[unsafe(no_mangle)]
fn miri_start(argc: isize, argv: *const *const u8) -> isize {
    let boot = boot_info::BootInfo::get(argc, argv).root_page_table;
    unsafe {
        // Another page table, which maps physical memory at `WINDOW` too; the boot one does not.
        prepare_paging();
        kern_miri_alloc_pages(PT + 0x1000, 1);
        kern_miri_pool_born(at(KERNEL + PT + 0x1000), 0x1000, 0x1000);
        at(KERNEL + PT + (WINDOW >> 39) * 8).cast::<usize>().write((PT + 0x1000) | 3);
        at(KERNEL + PT + 0x1000).cast::<usize>().write(0x83); // 1 GiB from 0 on
        assert!(boot != 0 && boot != PT);
        kern_miri_alloc_pages(SRC, 1);
        write_frames(SRC, &7u8, 1);
        kern_miri_set_root_page_table(boot);
        let (mut byte, mut fault) = (0u8, [0usize; 2]);
        assert_eq!(kern_miri_copy(&mut byte, at(WINDOW + SRC), 1, &mut fault), 0);
        assert_eq!(fault, [WINDOW + SRC, 1]);
        kern_miri_set_root_page_table(PT);
        assert_eq!(kern_miri_copy(&mut byte, at(WINDOW + SRC), 1, &mut fault), 1);
        assert_eq!(byte, 7);
    }
    0
}
