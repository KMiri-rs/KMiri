//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! A part of a block goes back (`kern_miri_pool_died`) with an object on it that
//! starts in the part that stays: the object ended, and the allocator may hand
//! out the bytes of it that are left. An object that only reaches up to the part
//! that goes back lives on.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/pool_born.rs"]
mod pool_born;

use pool_born::*;

fn main() {
    unsafe {
        pool();
        let up_to = kern_miri_object_born(block(0xfe0), 16, 8).cast::<u64>();
        up_to.write(3);
        let across = kern_miri_object_born(block(0xff8), 16, 8).cast::<u64>();
        across.write(4);
        kern_miri_pool_died(block(0x1000), 0x1000);
        let again = kern_miri_object_born(block(0xff8), 8, 8).cast::<u64>();
        again.write(5);
        assert_eq!((up_to.read(), again.read()), (3, 5));

        // One that ends where the part starts.
        kern_miri_object_died(again.cast(), 8, 8);
        kern_miri_pool_died(block(0), 0x1000);
        kern_miri_dealloc_pages(utils::DST, 2);
        utils::kern_miri_alloc_pages(utils::DST, 2);
        kern_miri_pool_born(block(0), POOL_SIZE, 0x1000);
        let last = kern_miri_object_born(block(0xff0), 16, 8).cast::<u64>();
        last.add(1).write(6);
        kern_miri_pool_died(block(0x1000), 0x1000);
        assert_eq!(last.add(1).read(), 6);
    }
}
