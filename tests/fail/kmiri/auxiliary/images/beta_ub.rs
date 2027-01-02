pub fn start(_: usize) {
    let byte = std::mem::MaybeUninit::<u8>::uninit();
    let _value = unsafe { byte.assume_init() };
}
