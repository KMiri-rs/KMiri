//@revisions: stack tree
//@compile-flags: -Zkmiri-toml=dev/test_utils/pflash-cfi01.toml -Zmiri-permissive-provenance
//@[tree]compile-flags: -Zmiri-tree-borrows

//! A kernel keeps a shared reference into flash (a header it parsed, say)
//! and then erases that sector. The flash writes the array, through no
//! pointer of the kernel's: as a write the reference does not come from, it
//! invalidates the reference, and the next read through it is reported.

use std::ptr::with_exposed_provenance_mut;

const FLASH: usize = 0x400_0000;

unsafe fn write(offset: usize, value: u32) {
    unsafe { with_exposed_provenance_mut::<u32>(FLASH + offset).write_volatile(value) }
}

fn main() {
    unsafe {
        let header: &'static [u8; 16] = &*with_exposed_provenance_mut::<[u8; 16]>(FLASH);
        let name = &header[4..10];
        write(0, 0x20);
        write(0, 0xff);
        std::hint::black_box(name[0]); //~[stack] ERROR: /read access .* tag does not exist in the borrow stack/
        //~[tree]^ ERROR: /read access through .* is forbidden/
    }
}
