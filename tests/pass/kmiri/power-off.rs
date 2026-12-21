//@compile-flags: -Zkmiri-toml=dev/test_utils/smp2-no-switch.toml
//! `kern_miri_power_off` ends the run at once, on every CPU, with the exit code
//! it is given. What the kernel still holds is no leak.

#[path = "../../../dev/test_utils/smp.rs"]
mod smp;

unsafe extern "Rust" {
    fn kern_miri_power_off(code: u32) -> !;
}

fn cpu1(_: usize) {
    std::mem::forget(Box::new(1));
    unsafe { kern_miri_power_off(0) }
}

fn main() {
    smp::start(1, cpu1, 0);
    loop {
        std::hint::spin_loop();
    }
}
