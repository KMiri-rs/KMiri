//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! A mapped block (see vmap) has the size it was announced with, even when its
//! last page is mapped further: one byte past it is out of bounds.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/vmap.rs"]
mod vmap;

use vmap::*;

fn main() {
    unsafe {
        frames();
        let object = block(0x2800);
        object.add(0x2800).write(1); //~ ERROR: beyond the end of the allocation
    }
}
