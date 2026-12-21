//@compile-flags: -Zkmiri-toml=dev/test_utils/no-paging.toml

//! Without `cmdline` and `[initrd]` in the KMiri config (see
//! boot-cmdline-initrd), the boot loader passed neither: the address and the
//! length are 0.

unsafe extern "Rust" {
    fn kern_miri_cmdline(len: *mut usize) -> usize;
    fn kern_miri_initrd(len: *mut usize) -> usize;
}

fn main() {
    let mut len = 1;
    assert_eq!(unsafe { kern_miri_cmdline(&mut len) }, 0);
    assert_eq!(len, 0);
    len = 1;
    assert_eq!(unsafe { kern_miri_initrd(&mut len) }, 0);
    assert_eq!(len, 0);
}
