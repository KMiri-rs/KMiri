unsafe extern "Rust" {
    fn kern_miri_u_call(nr: usize, args: *const usize, ret: *mut usize);
}
unsafe extern "C" {
    fn adjust(v: usize) -> usize;
    static mut counter: usize;
}

#[thread_local]
static mut TLS: usize = 7;
#[thread_local]
static IMMUT_TLS: usize = 99;
static mut ZERO: usize = 0;
static ZST: () = ();

struct Table {
    data: *mut usize,
    callback: unsafe extern "C" fn(usize) -> usize,
}
unsafe impl Sync for Table {}
static TABLE: Table = Table { data: &raw mut super::STATE, callback: super::transform };
static NESTED: &Table = &Table { data: &raw mut super::STATE, callback: super::transform };

pub fn call(nr: usize, args: [usize; 6]) {
    unsafe { kern_miri_u_call(nr, args.as_ptr(), [0; 4].as_mut_ptr()) };
}

#[inline(never)]
fn switch_here() {}

pub fn start(sp: usize) {
    let token = (sp - 0x4000_e000) / 16;
    unsafe {
        let initial = *TABLE.data;
        *TABLE.data += token;
        TLS += token;
        let () = ZST;
        let slen = core::ffi::CStr::from_ptr(c"kmiri".as_ptr()).to_bytes().len();
        switch_here();
        ZERO += token;
        call(10, [initial, counter, TLS, ZERO, TABLE.data.addr(), (&raw const TLS).addr()]);
        call(
            11,
            [
                (TABLE.callback)(counter),
                adjust(ZERO),
                TLS,
                TABLE.callback as usize,
                *NESTED.data,
                IMMUT_TLS + slen,
            ],
        );
    }
}
