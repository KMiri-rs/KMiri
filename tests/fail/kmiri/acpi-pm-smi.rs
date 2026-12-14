//@compile-flags: -Zkmiri-toml=dev/test_utils/acpi-q35.toml -Zmiri-permissive-provenance

//! A value other than the ACPI enable and disable values written to the SMI
//! command port 0xb2 (see acpi-q35-pm) raises an SMI, which SeaBIOS enables
//! on q35. KMiri models no SMM, and reports it.

unsafe extern "Rust" {
    fn kern_miri_port_write(port: u16, size: usize, value: u32);
}

fn main() {
    unsafe {
        kern_miri_port_write(0xb2, 1, 0xf1); //~ ERROR: KMiri models no SMM
    }
}
