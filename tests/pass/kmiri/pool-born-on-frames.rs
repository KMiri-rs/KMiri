//@compile-flags: -Zkmiri-toml=dev/test_utils/physical-copy.toml -Zmiri-permissive-provenance

//! Page frames that become a pool (`kern_miri_pool_born`) keep what they
//! hold: a frame that the page allocator zeroed reads as zero through the
//! pool. While the pool lives its pages are not raw memory; when it ends
//! without the frames going back, they are raw memory again.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;

use utils::*;

unsafe extern "Rust" {
    fn kern_miri_pool_born(ptr: *mut u8, size: usize, align: usize);
    fn kern_miri_pool_died(ptr: *mut u8, size: usize);
    fn kern_miri_dealloc_pages(paddr: usize, count: usize);
}

const PAGE: usize = 0x1000;

fn main() {
    unsafe {
        prepare_paging();
        kern_miri_alloc_pages(SRC, 2);
        zero_frames(SRC, 2);
        kern_miri_pool_born(at(LINEAR + SRC), 2 * PAGE, PAGE);
        // The zeroes are there, across the page boundary too.
        let p = at(LINEAR + SRC + PAGE - 4).cast::<u64>();
        assert_eq!(p.read_unaligned(), 0);
        p.write_unaligned(0x0102_0304_0506_0708);
        assert_eq!(at(LINEAR + SRC + PAGE).read(), 0x04);

        // The second page goes back to being raw memory, the first stays a pool.
        kern_miri_pool_died(at(LINEAR + SRC + PAGE), PAGE);
        assert_eq!(at(LINEAR + SRC + PAGE - 4).cast::<u32>().read(), 0x0506_0708);
        zero_frames(SRC + PAGE, 1);
        kern_miri_alloc_pages(DST, 1);
        kern_miri_copy(at(LINEAR + DST), at(LINEAR + SRC + PAGE), 8, std::ptr::null_mut());

        // Frames go back with the pool on them.
        kern_miri_dealloc_pages(SRC, 2);
        kern_miri_dealloc_pages(DST, 1);
    }
}
