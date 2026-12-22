//@run-native
//@ignore-target: windows # no libpthread
//! A strong definition of a symbol replaces the weak one of another crate also for the code of
//! that other crate: for direct calls and for function pointers. Kernels use this for a default
//! that the user of a crate can replace. Without a strong definition, the weak one is used.

use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};

use cross_crate_items::weak;

#[no_mangle]
fn weak_overridden_fn() -> &'static str {
    "strong"
}

#[no_mangle]
extern "C" fn weak_overridden_thread(_arg: *mut c_void) -> *mut c_void {
    STRONG_THREAD_RAN.store(true, Ordering::Relaxed);
    ptr::null_mut()
}

static STRONG_THREAD_RAN: AtomicBool = AtomicBool::new(false);

fn main() {
    // Uses in the crate of the weak definitions.
    assert_eq!(weak::call(), ["strong", "weak"]);
    assert_eq!(weak::pointers().map(|f| f()), ["strong", "weak"]);

    // Uses of the weak definitions here.
    assert_eq!(weak::weak_overridden_fn(), "strong");
    assert_eq!(weak::weak_only_fn(), "weak");

    // A pointer that Miri itself calls: the start routine of a thread.
    unsafe {
        let mut thread: libc::pthread_t = std::mem::zeroed();
        assert_eq!(
            libc::pthread_create(&mut thread, ptr::null(), weak::thread_pointer(), ptr::null_mut()),
            0
        );
        assert_eq!(libc::pthread_join(thread, ptr::null_mut()), 0);
    }
    assert!(STRONG_THREAD_RAN.load(Ordering::Relaxed));
}
