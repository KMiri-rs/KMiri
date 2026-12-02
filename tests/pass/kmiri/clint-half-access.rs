//@compile-flags: -Zkmiri-toml=dev/test_utils/clint.toml -Zmiri-permissive-provenance
//! `mtimecmp` and `mtime` can be accessed as two 4-byte halves, the low one at
//! the register's address, as 32-bit software (and some 64-bit software)
//! does.

#[path = "../../../dev/test_utils/clint.rs"]
mod clint;

use std::ptr::{read_volatile, write_volatile};

const MTIMECMP0: usize = clint::BASE + 0x4000;
const MTIME: usize = clint::BASE + 0xbff8;

fn main() {
    unsafe {
        write_volatile(MTIMECMP0 as *mut u32, 0x89ab_cdef);
        write_volatile((MTIMECMP0 + 4) as *mut u32, 0x0123_4567);
        assert_eq!(clint::mtimecmp(0), 0x0123_4567_89ab_cdef);
        assert_eq!(read_volatile((MTIMECMP0 + 4) as *const u32), 0x0123_4567);
        // Writing one half keeps the other.
        write_volatile(MTIMECMP0 as *mut u32, 0);
        assert_eq!(clint::mtimecmp(0), 0x0123_4567_0000_0000);

        write_volatile((MTIME + 4) as *mut u32, 1);
        let high = read_volatile((MTIME + 4) as *const u32);
        assert_eq!(high, 1);
        assert_eq!(clint::mtime() >> 32, 1);
        // Time goes on between two reads.
        let low = read_volatile(MTIME as *const u32);
        assert!(u64::from(low) <= clint::mtime() & 0xffff_ffff);
    }
}
