//@compile-flags: -Zkmiri-toml=dev/test_utils/acpi-q35.toml -Zmiri-permissive-provenance

//! KMiri cannot suspend the machine and wake it: the sleep type of `\_S3`
//! (1) with SLP_EN in PM1 control (see acpi-q35-pm) is reported.

unsafe extern "Rust" {
    fn kern_miri_port_write(port: u16, size: usize, value: u32);
}

fn main() {
    unsafe {
        kern_miri_port_write(0x604, 2, 1 << 10 | 1 << 13); //~ ERROR: KMiri cannot suspend the machine
    }
}
