//@compile-flags: -Zkmiri-toml=dev/test_utils/acpi-q35.toml -Zmiri-permissive-provenance

//! The interrupt of the PM timer (see acpi-q35-pm), an SCI that QEMU raises
//! while the timer status bit is set, is not modelled: setting TMR_EN in PM1
//! enable is reported.

unsafe extern "Rust" {
    fn kern_miri_port_write(port: u16, size: usize, value: u32);
}

fn main() {
    unsafe {
        kern_miri_port_write(0x602, 2, 1); //~ ERROR: the PM timer's interrupt
    }
}
