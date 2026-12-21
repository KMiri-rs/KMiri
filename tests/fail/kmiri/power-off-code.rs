//! The operating system keeps the low 8 bits of an exit code: 256 would say
//! that all went well.

unsafe extern "Rust" {
    fn kern_miri_power_off(code: u32) -> !;
}

fn main() {
    unsafe { kern_miri_power_off(256) } //~ ERROR: the exit code 256 is not in 0..=255
}
