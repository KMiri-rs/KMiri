//@compile-flags: -Zkmiri-toml=dev/test_utils/smp2-paging.toml -Zmiri-permissive-provenance
//! `kern_miri_link_section_copy` copies the CPU-local section; KMiri does not
//! lay out another link section as one segment that could be copied.

unsafe extern "Rust" {
    fn kern_miri_link_section_copy(name: *const u8, name_len: usize, dst: usize);
}

fn main() {
    let name = ".data";
    unsafe { kern_miri_link_section_copy(name.as_ptr(), name.len(), 0x0200_0000) }; //~ ERROR: lays out only `.cpu_local`
}
