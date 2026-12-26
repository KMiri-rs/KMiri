//! An interrupt before each statement of a function, one per run. Between
//! loading the pointer and using it, the handler frees what is used; before
//! that and after it, the program ends well, with a value that depends on when
//! the interrupt came.

#[path = "../../dev/test_utils/irq.rs"]
mod irq;

static mut SLOT: *mut u64 = std::ptr::null_mut();

fn entry(_kind: u32, _line: u32) {
    irq::next_tick();
    unsafe {
        let old = SLOT;
        SLOT = Box::into_raw(Box::new(*old + 1));
        drop(Box::from_raw(old));
    }
}

#[inline(never)]
fn read_slot() -> u64 {
    unsafe {
        let p = SLOT;
        *p
    }
}

#[inline(never)]
fn booted() {}

/// The interrupt that a run with `mode = "hold"` holds back.
#[inline(never)]
fn raise() {
    irq::raise();
}

fn main() {
    unsafe { SLOT = Box::into_raw(Box::new(1)) };
    irq::register_entry(entry);
    irq::start_timer();
    booted();
    raise();
    let mut value = 0;
    for _ in 0..3 {
        value = value * 10 + read_slot();
    }
    println!("value={value}");
}
