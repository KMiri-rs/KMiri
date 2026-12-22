#![feature(linkage)]

/// Async closure in an external crate — required because decoder.rs is only called for
/// defs loaded from .rmeta files, not local crate defs.
pub fn returns_async_closure() -> impl futures::Sink<(), Error = std::io::Error> {
    futures::sink::unfold((), async |(), ()| Ok::<_, std::io::Error>(()))
}

/// Weak definitions, and code of the same crate that uses them. The program that links this crate
/// has strong definitions of the `weak_overridden_*` symbols.
pub mod weak {
    use std::ffi::c_void;

    #[linkage = "weak"]
    #[no_mangle]
    pub fn weak_overridden_fn() -> &'static str {
        "weak"
    }

    #[linkage = "weak"]
    #[no_mangle]
    pub fn weak_only_fn() -> &'static str {
        "weak"
    }

    #[linkage = "weak"]
    #[no_mangle]
    pub extern "C" fn weak_overridden_thread(_arg: *mut c_void) -> *mut c_void {
        panic!("the weak definition runs")
    }

    /// Direct calls.
    pub fn call() -> [&'static str; 2] {
        [weak_overridden_fn(), weak_only_fn()]
    }

    /// Function pointers.
    pub fn pointers() -> [fn() -> &'static str; 2] {
        [weak_overridden_fn, weak_only_fn]
    }

    pub fn thread_pointer() -> extern "C" fn(*mut c_void) -> *mut c_void {
        weak_overridden_thread
    }
}
