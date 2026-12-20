//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! A kernel maps frames that are scattered in physical memory at consecutive
//! virtual addresses and uses the range as one block (`vmalloc`). It tells
//! KMiri with `kern_miri_vmap_born` after mapping and `kern_miri_vmap_died`
//! before unmapping: in between, the range is one allocation, and every byte
//! of it is also reached through the frame's other mapping (the linear one).
//!
//! What the frames held before (written through the linear mapping, as a
//! kernel zeroes a frame it maps) is in the object, a pointer stored there
//! keeps its provenance, and what the object holds at the end goes back to
//! the frames.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/vmap.rs"]
mod vmap;

use vmap::*;

static TARGET: u64 = 42;

fn main() {
    unsafe {
        frames();
        // Before the object exists: through the linear mapping only.
        linear(1, 8).cast::<u64>().write(0x11);
        linear(0, 0x10).cast::<*const u64>().write(&raw const TARGET);

        let object = kern_miri_vmap_born(utils::at(VM), 0x2800);
        assert_eq!(object.addr(), VM);
        // What the frames held.
        assert_eq!(object.add(0x1008).cast::<u64>().read(), 0x11);
        assert_eq!(*object.add(0x10).cast::<*const u64>().read(), 42);
        // Across the boundary of two pages whose frames do not follow each other.
        object.add(0xffc).cast::<u64>().write_unaligned(0x2222_2222_3333_3333);
        assert_eq!(linear(0, 0xffc).cast::<u32>().read(), 0x3333_3333);
        assert_eq!(linear(1, 0).cast::<u32>().read(), 0x2222_2222);
        // Written through the linear mapping, read through the object, and
        // through an address with no provenance.
        linear(2, 0x10).cast::<u64>().write(0x44);
        assert_eq!(object.add(0x2010).cast::<u64>().read(), 0x44);
        assert_eq!(utils::at(VM + 0x2010).cast::<u64>().read(), 0x44);
        // The last byte.
        object.add(0x27ff).write(7);

        kern_miri_vmap_died(object);
        // What the object held is in the frames again.
        assert_eq!(linear(0, 0xffc).cast::<u32>().read(), 0x3333_3333);
        assert_eq!(linear(2, 0x7ff).read(), 7);
        assert_eq!(*linear(0, 0x10).cast::<*const u64>().read(), 42);

        // The frames go back to the page allocator, and the range can be
        // mapped again.
        kern_miri_pool_died(linear(2, 0), 0x1000);
        kern_miri_dealloc_pages(FRAMES[2], 1);
        let again = kern_miri_vmap_born(utils::at(VM), 0x2000);
        assert_eq!(again.add(0x1008).cast::<u64>().read(), 0x11);
        kern_miri_vmap_died(again);
    }
}
