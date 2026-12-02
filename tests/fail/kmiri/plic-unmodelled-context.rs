//@compile-flags: -Zkmiri-toml=dev/test_utils/plic-uart.toml -Zmiri-permissive-provenance
//! The PLIC model has one target, context 0; an access to another context's
//! registers is reported.

fn main() {
    // The threshold of context 1.
    unsafe { std::ptr::read_volatile(0xc201000 as *const u32) }; //~ ERROR: is not one of its modelled registers
}
