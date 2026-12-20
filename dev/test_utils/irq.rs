//! KMiri interrupt shims shared by the IRQ regression tests.

#![allow(dead_code)]

unsafe extern "Rust" {
    fn kern_miri_irq_is_enabled() -> bool;
    fn kern_miri_irq_disable();
    fn kern_miri_irq_enable();
    fn kern_miri_register_irq_entry(entry: extern "Rust" fn(u8));
    fn kern_miri_test_raise_irq(vector: u8);
    fn kern_miri_wait_for_interrupt(enable_irq: bool);
    fn kern_miri_irq_source_set_enabled(vector: u8, enabled: bool);
    fn kern_miri_irq_source_is_pending(vector: u8) -> bool;
}

pub struct IrqGuard {
    was_enabled: bool,
}

impl IrqGuard {
    pub fn new() -> Self {
        let was_enabled = unsafe { kern_miri_irq_is_enabled() };
        unsafe { kern_miri_irq_disable() };
        Self { was_enabled }
    }
}

impl Drop for IrqGuard {
    fn drop(&mut self) {
        if self.was_enabled {
            unsafe { kern_miri_irq_enable() };
        }
    }
}

pub fn raise(vector: u8) {
    unsafe { kern_miri_test_raise_irq(vector) };
}

pub fn register_entry(entry: extern "Rust" fn(u8)) {
    unsafe { kern_miri_register_irq_entry(entry) };
}

/// The local APIC of `[lapic]` at its default address, for tests that run
/// without paging, where its registers are at their physical address.
const LAPIC: usize = 0xfee0_0000;

fn lapic_read(reg: usize) -> u32 {
    unsafe { std::ptr::with_exposed_provenance::<u32>(LAPIC + reg).read_volatile() }
}

fn lapic_write(reg: usize, value: u32) {
    unsafe { std::ptr::with_exposed_provenance_mut::<u32>(LAPIC + reg).write_volatile(value) }
}

/// Makes the timer of this CPU's local APIC the CPU's tick with `vector`, as
/// a kernel does, and returns once the CPU has taken its first interrupt,
/// which the registered entry receives like any other. From then on each
/// count of the injection counters of `[irq]` that fires makes the timer
/// expire early: time moves on to its expiry and the local APIC sends
/// `vector`. By itself the timer expires only every second (10^9 counts, more
/// basic blocks than a test runs). Interrupts must be on.
pub fn start_timer(vector: u8) {
    const LVT_TIMER: usize = 0x320;
    const INITIAL_COUNT: usize = 0x380;
    const CURRENT_COUNT: usize = 0x390;
    const DIVIDE: usize = 0x3e0;
    const IRR: usize = 0x200;
    const DIVIDE_BY_1: u32 = 0xb;
    const PERIODIC: u32 = 1 << 17;
    const SVR: usize = 0xf0;
    const SVR_ENABLE: u32 = 1 << 8;
    let requested =
        || lapic_read(IRR + 0x10 * (vector as usize / 32)) & 1 << (vector % 32) != 0;
    // The local APIC of a CPU other than the first starts disabled in
    // software, which masks its timer; a kernel enables it.
    lapic_write(SVR, lapic_read(SVR) | SVR_ENABLE);
    lapic_write(DIVIDE, DIVIDE_BY_1);
    // A first, short count that expires by itself: until the CPU has taken an
    // interrupt of its timer the counters leave the timer alone.
    lapic_write(LVT_TIMER, vector.into());
    lapic_write(INITIAL_COUNT, 100);
    while lapic_read(CURRENT_COUNT) != 0 || requested() {
        std::hint::spin_loop();
    }
    // The long count before the periodic mode: periodic with the short count,
    // the timer would expire every 101 counts until the next write.
    lapic_write(INITIAL_COUNT, 1_000_000_000);
    lapic_write(LVT_TIMER, u32::from(vector) | PERIODIC);
}

/// Sends `vector` to CPU `cpu` through the local APIC of `[lapic]`, as a
/// kernel does: the destination's APIC ID to the high half of the interrupt
/// command register, then the vector (fixed delivery) to its low half, which
/// sends it. For tests that run without paging, where the registers are at
/// their physical address.
pub fn send_ipi(cpu: usize, vector: u8) {
    const ICR_LOW: usize = 0xfee0_0300;
    const ICR_HIGH: usize = 0xfee0_0310;
    unsafe {
        std::ptr::with_exposed_provenance_mut::<u32>(ICR_HIGH).write_volatile((cpu as u32) << 24);
        std::ptr::with_exposed_provenance_mut::<u32>(ICR_LOW).write_volatile(vector.into());
    }
}

pub fn enable() {
    unsafe { kern_miri_irq_enable() };
}

pub fn disable() {
    unsafe { kern_miri_irq_disable() };
}

pub fn halt() {
    unsafe { kern_miri_wait_for_interrupt(true) }
}

pub fn set_source_enabled(vector: u8, enabled: bool) {
    unsafe { kern_miri_irq_source_set_enabled(vector, enabled) }
}

pub fn source_is_pending(vector: u8) -> bool {
    unsafe { kern_miri_irq_source_is_pending(vector) }
}
