//@compile-flags: -Zkmiri-toml=dev/test_utils/acpi-q35.toml -Zmiri-permissive-provenance

//! The FADT's reset value (0xf) written to its reset register, the reset
//! control register at port 0xcf9 (see acpi-q35-pm), resets the machine on
//! q35. KMiri cannot restart the machine, and reports it.

unsafe extern "Rust" {
    fn kern_miri_port_write(port: u16, size: usize, value: u32);
}

fn main() {
    unsafe {
        kern_miri_port_write(0xcf9, 1, 0xf); //~ ERROR: KMiri cannot restart the machine
    }
}
