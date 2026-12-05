//@compile-flags: -Zkmiri-toml=dev/test_utils/kalloc-file.toml -Zmiri-permissive-provenance
//! A `[[kalloc]]` region with a `file` holds the file's bytes when the program
//! starts, and zeros after them, as memory that a loader filled before reset
//! (QEMU's `-device loader`).

const IMAGE: usize = 0x200_0000;
const SIZE: usize = 0x1000;
const FILE: &[u8] = b"KMiri loaded this before the program started.\n";

fn main() {
    let image: *const [u8; SIZE] = std::ptr::with_exposed_provenance(IMAGE);
    let image = unsafe { &*image };
    assert_eq!(&image[..FILE.len()], FILE);
    assert!(image[FILE.len()..].iter().all(|&byte| byte == 0));
}
