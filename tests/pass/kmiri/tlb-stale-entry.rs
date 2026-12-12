//@compile-flags: -Zkmiri-toml=dev/test_utils/tlb.toml -Zmiri-permissive-provenance
//! With `[tlb]`, a CPU keeps using a translation it cached until the entry is
//! flushed. An access through an entry that the page table no longer backs
//! goes to the frame of the entry and is reported as a warning, once for each
//! entry.

#[path = "../../../dev/test_utils/physical_copy.rs"]
mod utils;
#[path = "../../../dev/test_utils/tlb_util.rs"]
mod tlb;

use tlb::*;

fn main() {
    unsafe {
        prepare();
        map(0, A | PRESENT | WRITABLE);
        map(1, A | PRESENT | WRITABLE | GLOBAL);
        map(2, A | PRESENT);

        // The CPU caches the translation of page 0. The page table changes;
        // the CPU still reaches frame A, until the entry is flushed.
        assert_eq!(read(0), 0xa0);
        map(0, B | PRESENT | WRITABLE);
        assert_eq!(read(0), 0xa0);
        assert_eq!(read(0), 0xa0);
        kern_miri_tlb_flush_addr(U);
        assert_eq!(read(0), 0xb0);

        // Flushing another page leaves the entry; flushing all drops it.
        map(0, A | PRESENT | WRITABLE);
        kern_miri_tlb_flush_addr(U + PAGE);
        assert_eq!(read(0), 0xb0);
        kern_miri_tlb_flush_all(false);
        assert_eq!(read(0), 0xa0);

        // The entry of a global page stays when the others are flushed.
        assert_eq!(read(1), 0xa0);
        map(1, B | PRESENT | WRITABLE | GLOBAL);
        kern_miri_tlb_flush_all(false);
        assert_eq!(read(1), 0xa0);
        kern_miri_tlb_flush_all(true);
        assert_eq!(read(1), 0xb0);

        // Setting the root page table flushes nothing.
        assert_eq!(read(0), 0xa0);
        map(0, B | PRESENT | WRITABLE);
        utils::kern_miri_set_root_page_table(utils::PT);
        assert_eq!(read(0), 0xa0);

        // A write through an entry that was cached read-only walks the page
        // table again: it reaches the frame that is mapped now. No warning.
        assert_eq!(read(2), 0xa0);
        map(2, B | PRESENT | WRITABLE);
        write(2, 0xb2);
        assert_eq!(read(2), 0xb2);
    }
}
