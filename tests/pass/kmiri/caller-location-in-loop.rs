//@compile-flags: -Zkmiri-toml=dev/test_utils/no-paging.toml
//! Repeated track_caller calls must not consume a new slot in the fixed
//! kernel image on every iteration. Address reuse here is a KMiri property.

use std::panic::Location;

#[track_caller]
fn site() -> &'static Location<'static> {
    Location::caller()
}

fn main() {
    let mut previous: Option<&Location<'_>> = None;
    for _ in 0..128 {
        let here = site();
        if let Some(last) = previous {
            assert!(std::ptr::eq(here, last));
        }
        previous = Some(here);
    }
    let other = site();
    assert_ne!(previous.unwrap().line(), other.line());
    assert_eq!(other.file(), file!());
}
