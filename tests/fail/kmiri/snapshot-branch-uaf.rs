//@compile-flags: -Zkmiri-toml=dev/test_utils/snapshot-branches.toml
//! An error in one of the runs that share their beginning (pass/kmiri/snapshot-branches.rs)
//! is an error of the whole, and the other one runs all the same: here the
//! interrupt frees what `read_slot` is about to read.

#[path = "../../../dev/test_utils/irq.rs"]
mod irq;

static mut SLOT: *mut u64 = std::ptr::null_mut();

fn entry(_kind: u32, _line: u32) {
    irq::next_tick();
    unsafe {
        let old = SLOT;
        SLOT = Box::into_raw(Box::new(2));
        drop(Box::from_raw(old));
    }
}

#[inline(never)]
fn booted() {}

#[inline(never)]
fn read_slot() -> u64 {
    unsafe {
        let p = SLOT;
        *p //~ ERROR: has been freed
    }
}

fn main() {
    unsafe { SLOT = Box::into_raw(Box::new(1)) };
    irq::register_entry(entry);
    irq::start_timer();
    booted();
    eprintln!("value {}", read_slot());
}
