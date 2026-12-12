//@compile-flags: -Zkmiri-toml=dev/test_utils/cpu-reg.toml

//! The register file has six kinds of registers, numbered 0 to 5 (see
//! cpu-reg-file).

unsafe extern "Rust" {
    fn kern_miri_cpu_reg_read(kind: u32, index: u32) -> u64;
}

fn main() {
    unsafe { kern_miri_cpu_reg_read(6, 0) }; //~ ERROR: there is no register kind 6
}
