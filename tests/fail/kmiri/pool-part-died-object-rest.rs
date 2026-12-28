//@revisions: before after pages
//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! What is left of an object that ended with a part of its block
//! (`pool-part-died-object-across`) is memory that the allocator has back, and
//! holds nothing, whatever the block held there before the object: `before` the part or
//! `after` it, and also if the page allocator takes back the `pages` themselves.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/pool_born.rs"]
mod pool_born;

use pool_born::*;

fn main() {
    unsafe {
        pool();
        let rest = block(if cfg!(after) { 0x1000 } else { 0xff8 }).cast::<u64>();
        rest.write(1);
        let object = kern_miri_object_born(block(0xff8), 16, 8).cast::<u64>();
        object.write(4);
        object.add(1).write(4);
        if cfg!(before) {
            kern_miri_pool_died(block(0x1000), 0x1000);
        } else if cfg!(after) {
            kern_miri_pool_died(block(0), 0x1000);
        } else {
            kern_miri_dealloc_pages(utils::DST + 0x1000, 1);
        }
        rest.read(); //~ ERROR: uninitialized
    }
}
