//@compile-flags: -Zkmiri-toml=dev/test_utils/link-section-array.toml

//! A `[[link_section]]` as the `linkme` crate uses one for a distributed
//! slice: besides its elements, the section holds a zero-sized static that
//! keeps the section alive, which takes no room in it, as with a linker. The
//! bounds are declared as statics of the element type; the bounds of a slice
//! without elements are equal, whatever the size of the element type.

use std::ptr::addr_of;

#[repr(C)]
struct Entry {
    id: u64,
    value: [u64; 4],
}

#[used]
#[unsafe(link_section = ".kmiri_linkme")]
static KEEP: [Entry; 0] = [];
#[used]
#[unsafe(link_section = ".kmiri_linkme")]
static ONE: Entry = Entry { id: 10, value: [1; 4] };
#[used]
#[unsafe(link_section = ".kmiri_linkme")]
static TWO: Entry = Entry { id: 20, value: [2; 4] };

#[used]
#[unsafe(link_section = ".kmiri_linkme_empty")]
static KEEP_EMPTY: [Entry; 0] = [];

unsafe extern "C" {
    static __kmiri_linkme_start: Entry;
    static __kmiri_linkme_end: Entry;
    static __kmiri_linkme_empty_start: Entry;
    static __kmiri_linkme_empty_end: Entry;
}

fn slice(start: *const Entry, end: *const Entry) -> &'static [Entry] {
    unsafe { std::slice::from_raw_parts(start, end.offset_from_unsigned(start)) }
}

fn main() {
    let entries = slice(addr_of!(__kmiri_linkme_start), addr_of!(__kmiri_linkme_end));
    let mut found: Vec<_> = entries.iter().map(|entry| (entry.id, entry.value[3])).collect();
    found.sort();
    assert_eq!(found, [(10, 1), (20, 2)]);

    let empty = slice(addr_of!(__kmiri_linkme_empty_start), addr_of!(__kmiri_linkme_empty_end));
    assert!(empty.is_empty());
    assert_eq!((KEEP.len(), KEEP_EMPTY.len()), (0, 0));
}
