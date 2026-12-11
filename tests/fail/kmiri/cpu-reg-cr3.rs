//@compile-flags: -Zkmiri-toml=dev/test_utils/cpu-reg.toml

//! CR3 is not in the register file (see cpu-reg-file): it is the root of the
//! page table, which a kernel sets with `kern_miri_set_root_page_table`.

unsafe extern "Rust" {
    fn kern_miri_cpu_reg_write(kind: u32, index: u32, value: u64);
}

fn main() {
    unsafe { kern_miri_cpu_reg_write(1, 3, 0x1000) }; //~ ERROR: CR3 is the page table root
}
