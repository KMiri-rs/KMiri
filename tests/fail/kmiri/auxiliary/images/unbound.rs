unsafe extern "C" {
    fn kernel_only() -> usize;
}

pub fn start(_: usize) {
    unsafe { kernel_only() };
}
