//@compile-flags: -Zkmiri-toml=dev/test_utils/pool.toml -Zmiri-permissive-provenance
//! The allocator moves an object and hands out the old block. Whoever still
//! uses the old pointer, even before `kern_miri_object_realloc_end`, accesses
//! an object that has ended, and not the new one there.

unsafe extern "Rust" {
    fn kern_miri_object_born(ptr: *mut u8, size: usize, align: usize) -> *mut u8;
    fn kern_miri_object_realloc_begin(ptr: *mut u8) -> *mut u8;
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
        let raw = kern_miri_object_realloc_begin(old);
        std::ptr::copy_nonoverlapping(raw, block(0x400), 16);
        let other = kern_miri_object_born(block(0x100), 16, 8);
        other.cast::<u64>().write(8);
        assert_eq!(other.cast::<u64>().read(), 8);
        old.cast::<u64>().read(); //~ERROR: has been freed
    }
}
