//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! A heap that maps one more frame behind its end when it is full, as that of
//! Redox does, and announces that frame as one more block. What is in the heap
//! stays, and an object can lie across the end of a block.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/vmap.rs"]
mod vmap;

use vmap::*;

fn main() {
    unsafe {
        frames();
        let heap = block(0x1000);
        heap.write(1);
        let a = kern_miri_object_born(heap.add(0x100), 16, 8);
        a.cast::<u64>().write(7);
        kern_miri_pool_born(heap.add(0x1000), 0x1000, 0x1000);
        assert_eq!(heap.read(), 1);
        let b = kern_miri_object_born(heap.add(0xff8), 16, 8);
        b.cast::<[u64; 2]>().write([8, 9]);
        kern_miri_pool_born(heap.wrapping_add(0x2000), 0x1000, 0x1000);
        // Each of the two halves through the linear mapping, and by address.
        assert_eq!(linear(0, 0xff8).cast::<u64>().read(), 8);
        assert_eq!(linear(1, 0).cast::<u64>().read(), 9);
        linear(1, 0).cast::<u64>().write(90);
        assert_eq!(b.cast::<[u64; 2]>().read(), [8, 90]);
        assert_eq!(utils::at(VM + 0x1000).cast::<u64>().read(), 90);
        // What else is in the two blocks goes on.
        let c = kern_miri_object_born(heap.wrapping_add(0x1008), 8, 8);
        c.cast::<u64>().write(10);
        kern_miri_object_died(b, 16, 8);
        assert_eq!((a.cast::<u64>().read(), c.cast::<u64>().read()), (7, 10));
        // Across all three, and again over the freed bytes.
        kern_miri_object_died(c, 8, 8);
        let d = kern_miri_object_born(heap.add(0x800), 0x2000, 8);
        d.write_bytes(3, 0x2000);
        assert_eq!(linear(2, 0x7ff).read(), 3);
        kern_miri_object_died(a, 16, 8);
        kern_miri_object_died(d, 0x2000, 8);
        kern_miri_pool_died(heap, 0x3000);
    }
}
