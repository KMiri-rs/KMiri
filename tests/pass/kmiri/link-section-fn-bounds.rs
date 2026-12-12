//@revisions: stack tree
//@compile-flags: -Zkmiri-toml=dev/test_utils/link-section-array.toml -Zmiri-permissive-provenance
//@[tree]compile-flags: -Zmiri-tree-borrows

//! The bounds of a `[[link_section]]` may be declared as functions, as kernels
//! that take them from a linker script often do (`fn _syscall_table()`). Such
//! a symbol is only the address of the bound: a pointer made from it reaches
//! the elements of the section, also through a reference to them.

// Kernels cast the symbol straight to its address.
#![allow(function_casts_as_integer)]

#[repr(C)]
struct Entry {
    number: usize,
    name: &'static str,
}

#[used]
#[unsafe(link_section = ".kmiri_fn_bounds")]
static READ: Entry = Entry { number: 0, name: "read" };
#[used]
#[unsafe(link_section = ".kmiri_fn_bounds")]
static WRITE: Entry = Entry { number: 1, name: "write" };

unsafe extern "C" {
    fn __kmiri_fn_bounds_start();
    fn __kmiri_fn_bounds_end();
}

fn main() {
    let start = __kmiri_fn_bounds_start as usize;
    let end = __kmiri_fn_bounds_end as usize;
    assert_eq!(end - start, 2 * size_of::<Entry>());

    // A slice over the section, from the symbol itself and from its address.
    for first in [__kmiri_fn_bounds_start as *const Entry, start as *const Entry] {
        let entries = unsafe { std::slice::from_raw_parts(first, 2) };
        let mut found: Vec<_> = entries.iter().map(|entry| (entry.number, entry.name)).collect();
        found.sort();
        assert_eq!(found, [(0, "read"), (1, "write")]);
    }
    // The elements are the statics themselves.
    let first = unsafe { &*(__kmiri_fn_bounds_start as *const Entry) };
    assert!(std::ptr::eq(first, &READ) || std::ptr::eq(first, &WRITE));
}
