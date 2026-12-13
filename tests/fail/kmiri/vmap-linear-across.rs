//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! Through the linear mapping, the byte after the last one of a frame is the
//! first one of the next frame in physical memory, which is no part of the
//! vmap object (see vmap) when the next page of the object has another
//! frame: such an access does not reach the object.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/vmap.rs"]
mod vmap;

use vmap::*;

fn main() {
    unsafe {
        frames();
        let object = kern_miri_vmap_born(utils::at(VM), 0x3000);
        object.add(0xff8).cast::<u64>().write(1);
        object.add(0x1000).cast::<u64>().write(2);
        let _ = linear(0, 0xffc).cast::<u64>().read_unaligned(); //~ ERROR: dangling
    }
}
