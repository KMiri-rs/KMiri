//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-rng.toml -Zmiri-permissive-provenance
//@error-in-other-file: malformed descriptor chain

//! A virtio-rng descriptor whose next is itself: a loop.

#[path = "../../../dev/test_utils/virtio_rng.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        init_device();
        kern_miri_alloc_pages(DST, 1);
        phys::<u64>(DESC).write_volatile(DST as u64);
        phys::<u32>(DESC + 8).write_volatile(16);
        phys::<u16>(DESC + 12).write_volatile(2 | 1);
        phys::<u16>(DESC + 14).write_volatile(0);
        phys::<u16>(AVAIL + 4).write_volatile(0);
        phys::<u16>(AVAIL + 2).write_volatile(1);
        reg_write(0x050, 0);
    }
}
