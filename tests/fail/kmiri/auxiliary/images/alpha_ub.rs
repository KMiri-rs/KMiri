pub fn start(_: usize) {
    let bytes = [0u8; 1];
    let _ = unsafe { *bytes.as_ptr().add(1) };
}
