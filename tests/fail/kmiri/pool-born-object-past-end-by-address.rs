//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! An access by address that starts inside an object, not where it starts,
//! and reaches past its end is out of bounds of the object, although the pool
//! around it is live (see pool-born-objects): only an access from the start
//! of an object can be the allocator's access to its whole block.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/pool_born.rs"]
mod pool_born;

use pool_born::*;

fn main() {
    unsafe {
        pool();
        let object = kern_miri_object_born(block(0x40), 24, 8);
        object.write_bytes(0, 24);
        block(0x40 + 20).cast::<[u8; 8]>().read(); //~ ERROR: Undefined Behavior
    }
}
