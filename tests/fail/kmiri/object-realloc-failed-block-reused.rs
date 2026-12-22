//@compile-flags: -Zkmiri-toml=dev/test_utils/pool.toml -Zmiri-permissive-provenance
//! During a reallocation that fails, the allocator hands out the block of the
//! object, which stays there.

/// For both size and alignment, when who frees is not told the layout.
const LAYOUT_UNKNOWN: usize = usize::MAX;

unsafe extern "Rust" {
    fn kern_miri_object_born(ptr: *mut u8, size: usize, align: usize) -> *mut u8;
    fn kern_miri_object_died(ptr: *mut u8, size: usize, align: usize) -> *mut u8;
    fn kern_miri_object_realloc_begin(ptr: *mut u8) -> *mut u8;
    fn kern_miri_object_realloc_end(
        old: *mut u8,
        new: *mut u8,
        size: usize,
        align: usize,
    ) -> *mut u8;
}

const POOL: usize = 0x2000000;

/// The block at `POOL + offset`, reached through its address as an allocator does.
fn block(offset: usize) -> *mut u8 {
    std::ptr::with_exposed_provenance_mut(POOL + offset)
}

fn main() {
    unsafe {
        let old = kern_miri_object_born(block(0x100), 16, 8);
        kern_miri_object_realloc_begin(old);
        let other = kern_miri_object_born(block(0x108), 32, 8);
        kern_miri_object_died(other, LAYOUT_UNKNOWN, LAYOUT_UNKNOWN);
        kern_miri_object_realloc_end(old, std::ptr::null_mut(), 64, 8); //~ERROR: while it was reallocating the object there
    }
}
