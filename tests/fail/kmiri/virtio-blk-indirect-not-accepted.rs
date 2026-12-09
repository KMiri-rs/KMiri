//@compile-flags: -Zkmiri-toml=dev/test_utils/virtio-blk.toml -Zmiri-permissive-provenance
//@error-in-other-file: did not accept VIRTIO_F_INDIRECT_DESC

//! The head descriptor is INDIRECT, but VIRTIO_F_INDIRECT_DESC was not negotiated.

#[path = "../../../dev/test_utils/virtio_blk.rs"]
mod utils;

use utils::*;

fn main() {
    unsafe {
        init_device();
        kern_miri_alloc_pages(DST, 1);
        submit(T_IN, 1, DST);
        // descriptor 3: an indirect table of the three real descriptors at DESC
        phys::<u64>(DESC + 48).write_volatile(DESC as u64);
        phys::<u32>(DESC + 48 + 8).write_volatile(48);
        phys::<u16>(DESC + 48 + 12).write_volatile(4);
        phys::<u16>(DESC + 48 + 14).write_volatile(0);
        phys::<u16>(AVAIL + 4).write_volatile(3);
        notify();
    }
}
