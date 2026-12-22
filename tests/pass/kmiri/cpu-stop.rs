//@compile-flags: -Zkmiri-toml=dev/test_utils/smp2-no-switch.toml
//! `kern_miri_cpu_stop` stops a CPU for good, here from inside a handler, as a
//! kernel stops the other CPUs before it powers off. Neither its timer nor an
//! IPI wakes it, and the other CPU goes on.

#![no_main]

#[path = "../../../dev/test_utils/boot_info.rs"]
mod boot_info;
#[path = "../../../dev/test_utils/irq.rs"]
mod irq;
#[path = "../../../dev/test_utils/smp.rs"]
mod smp;

use std::sync::atomic::{AtomicUsize, Ordering};

unsafe extern "Rust" {
    fn kern_miri_cpu_stop() -> !;
}

static STATE: AtomicUsize = AtomicUsize::new(0);

fn handler(kind: u32, _line: u32) {
    assert_eq!((kind, smp::current()), (irq::IPI, 1));
    irq::set_timer(irq::now() + 100);
    assert_eq!(STATE.fetch_add(1, Ordering::SeqCst), 1);
    unsafe { kern_miri_cpu_stop() }
}

fn cpu1(_: usize) {
    irq::enable();
    STATE.store(1, Ordering::SeqCst);
    loop {
        std::hint::spin_loop();
    }
}

#[unsafe(no_mangle)]
fn miri_start(argc: isize, argv: *const *const u8) -> isize {
    let boot = boot_info::BootInfo::get(argc, argv);
    assert_eq!(boot.cpus, 2);
    irq::register_entry(handler);
    smp::start(1, cpu1, 0);
    while STATE.load(Ordering::SeqCst) == 0 {
        std::hint::spin_loop();
    }
    irq::send_ipi(1);
    while STATE.load(Ordering::SeqCst) == 1 {
        std::hint::spin_loop();
    }
    irq::send_ipi(1);
    for _ in 0..1000 {
        std::hint::spin_loop();
    }
    assert_eq!(STATE.load(Ordering::SeqCst), 2);
    0
}
