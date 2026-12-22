//@compile-flags: -Zkmiri-toml=dev/test_utils/pool.toml -Zmiri-permissive-provenance
//! An allocator hands the same block out again after it was freed; the new
//! object starts uninitialized and is independent of the old one.

/// For both size and alignment, when who frees is not told the layout.
const LAYOUT_UNKNOWN: usize = usize::MAX;

unsafe extern "Rust" {
    fn kern_miri_object_born(ptr: *mut u8, size: usize, align: usize) -> *mut u8;
    fn kern_miri_object_died(ptr: *mut u8, size: usize, align: usize) -> *mut u8;
}

const POOL: usize = 0x2000000;

/// The block at `POOL + offset`, reached through its address as an allocator does.
fn block(offset: usize) -> *mut u8 {
    std::ptr::with_exposed_provenance_mut(POOL + offset)
}

fn main() {
    unsafe {
        let old = kern_miri_object_born(block(0x100), 16, 8);
        old.cast::<u64>().write(7);
        kern_miri_object_died(old, LAYOUT_UNKNOWN, LAYOUT_UNKNOWN);
        let new = kern_miri_object_born(block(0x100), 32, 16).cast::<u64>();
        new.add(3).write(9);
        assert_eq!(new.add(3).read(), 9);
    }
}
